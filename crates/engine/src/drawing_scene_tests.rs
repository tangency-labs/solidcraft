use cad_geom::det::DetMath;
use std::sync::Arc;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::MAX_PLACEMENT_DEPTH;
use solidcraft_doc::drawing::DEFAULT_DPI;
use solidcraft_doc::drawing::fold::Axonometry;
use solidcraft_doc::drawing::length_format::LengthFormat;
use solidcraft_doc::drawing::projection_symbol::title_block_paper_in_line_group;
use solidcraft_doc::drawing::view::{Beside, DetailBoundary, Diagonal, View, ViewKind, ViewPlace};
use solidcraft_doc::drawing_view::{Exploded, ViewDirection, ViewOverrides};
use solidcraft_geom::cell::Projection;
use solidcraft_geom::drawing_sheet::DrawingBorderProfile;
use solidcraft_geom::drawing_view::{NamedView, ProjectedSide};
use solidcraft_geom::paper::line::{LineGroup, LineKind};
use solidcraft_geom::paper::{Clip, NoPictures, ObjectKind};
use solidcraft_geom::pixel_grid::GridWindow;
use solidcraft_kernel::api::record::Vec3;

use super::*;
use crate::schema::drawing_scene::{SheetPaperScene, SheetSceneResult};
use crate::schema::output_schema_for;
use crate::schema::tests::conforms;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap()
}

fn refused(s: &mut Session, id: &str, p: Value) -> String {
    s.execute(id, &p).unwrap_err().to_string()
}

/// The sheet assembly for fixtures that use the default drawing line group.
fn assemble_for_test<D: Borrow<Drawn>>(
    record: &Sheet,
    projection: Projection,
    text: &Set,
    images: &[Group],
    logos: &[Item],
    views: impl Iterator<Item = (u64, Vec2, D)>,
) -> Result<Assembly> {
    assemble(record, projection, projection_symbol_line_group(record, LineGroup::DEFAULT), text, images, logos, views)
}

/// A block 100 x 50 x 20 mm along X, Y and Z from the origin, and a drawing of it on A3 with the
/// ISO border and no title block, so its scene is the border and the views: the front view at 1:2
/// centred at (150, 150), and the view above it, the top view in third angle, lined up with it at
/// y 220. The session, the sheet and the two views' ids.
pub(crate) fn front_and_top() -> (Session, u64, [u64; 2]) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    front_and_top_of(s)
}

/// Makes view `view` one the sheet can't draw yet: shaded, in a position of its own (a joint the
/// design needn't have), which `not_drawable_apart` refuses before any joint is read. Written into
/// the drawing as the file holds it: no command makes it.
pub(crate) fn not_drawable_yet(s: &mut Session, view: u64) {
    use solidcraft_doc::drawing_view::{JointPose, Pose};
    let mut d = (**s.drawing("test").unwrap()).clone();
    let record = d.views.iter_mut().find(|v| v.id == view).unwrap();
    let settings = &mut Arc::make_mut(record).settings;
    settings.visual_style = Some(solidcraft_render::VisualStyle::Shaded);
    settings.pose = Some(Pose::Joints(vec![JointPose { joint: 1, values: vec![0.0] }].into()));
    s.doc_mut().put_drawing(Arc::new(d));
}

/// The reason [`not_drawable_yet`] gives.
pub(crate) const NOT_DRAWABLE_YET: &str = "not supported yet: a shaded view in a position of its own";

/// The flat pattern view's plate (#13030): rule `T2` (2 mm thick, K-factor 0.5, inner radius 1 mm),
/// a 100 x 60 mm base flange named `Plate` on XY, a 20 mm flange bent up along its edge y = 0, and a
/// drawing of it, open.
pub(crate) fn plate() -> Session {
    let mut s = Session::default();
    let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20}));
    run(&mut s, "drawing.create", json!({}));
    s
}

/// [`front_and_top`]'s drawing of the design `s`.
fn front_and_top_of(mut s: Session) -> (Session, u64, [u64; 2]) {
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(&mut d.sheets[0]).set_title_block(None);
    let mut id_source = solidcraft_doc::ids::IdSource::seeded(4890);
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    let mut add = |d: &mut Drawing, kind: ViewKind, place: ViewPlace, settings: ViewOverrides| {
        let id = d.allocate_id(&mut id_source).unwrap();
        d.add_views([Arc::new(View {
            id,
            sheet,
            kind,
            place,
            settings,
            reference_shown_percent: 0.0,
            centre_marks: None,
            label: None,
            rotation: 0.0,
            breaks: None,
            name: String::new(),
        })]);
        id
    };
    let half = ViewOverrides { scale: Some("1:2".parse().unwrap()), ..ViewOverrides::default() };
    let front = add(&mut d, ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) }, ViewPlace::At([150.0, 150.0]), half);
    let top = add(&mut d, ViewKind::Projected { parent: front, side: ProjectedSide::Above }, ViewPlace::Aligned(220.0), ViewOverrides::default());
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, sheet, [front, top])
}

/// Component `L{level}`, placed inside `L{level - 1}` (the design itself at level 0).
pub(crate) fn nest(s: &mut Session, level: u64) {
    let (component, parent) = (1000 + level, if level == 0 { 0 } else { 1000 + level - 1 });
    let doc = s.doc_mut();
    doc.components.push(solidcraft_doc::Component { id: component, name: format!("L{level}"), parent, ..Default::default() });
    let name = format!("L{level}");
    // From JSON, so a field another change adds to occurrences takes its default here.
    let occurrence = json!({"id": 5000 + level, "component": component, "parent": parent, "name": name});
    doc.occurrences.push(serde_json::from_value(occurrence).unwrap());
}

/// `change` run on the model with the drawing open closed, as the model can only be changed then,
/// and the drawing opened again; what `change` gave. Both through the commands, so the lines a
/// close keeps for the reopen are kept.
pub(crate) fn with_the_model<R>(s: &mut Session, change: impl FnOnce(&mut Session) -> R) -> R {
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(s, "drawing.close", json!({}));
    let changed = change(s);
    run(s, "drawing.open", json!({"drawing": drawing}));
    changed
}

/// Model command `id` run with `p` as [`with_the_model`] runs a change: its reply.
pub(crate) fn in_the_model(s: &mut Session, id: &str, p: Value) -> Value {
    with_the_model(s, |s| run(s, id, p))
}

/// `s` saved to a file called `file` (its extension picks the form) and opened from it in a new
/// session, with its drawing `drawing` open there.
pub(crate) fn reopened(s: &mut Session, drawing: u64, file: &str) -> Session {
    // A folder of each call's own: tests run side by side in one process.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let folder = crate::tests::Folder::new(&format!("reopened-{}", CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let path = folder.path(file);
    run(s, "file.save", json!({"path": path}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    run(&mut opened, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    opened
}

/// The drawing milestone's plate (acceptance case 84, #4894) by its script: 100 x 80 x 20 mm with
/// two bores of 10, sized from its parameters, and a drawing of it, open, with a top view at 1:2 on
/// its A3 sheet. The session and the top view's reply.
pub(crate) fn milestone_plate_script() -> (Session, Value) {
    let mut s = Session::default();
    let script: Value = serde_json::from_str(include_str!("../../../examples/acceptance/drawing_m2.json")).unwrap();
    let mut made = s.run_script(&script).unwrap();
    let top = made.pop().unwrap();
    (s, top)
}

/// Part `Part` with a 10 mm cube `Cube` from the origin, placed twice: the second copy 30 mm along
/// X. The session and the two occurrences.
pub(crate) fn two_cubes() -> (Session, [u64; 2]) {
    let mut s = Session::default();
    let created = run(&mut s, "component.create", json!({"name": "Part"}));
    let first = created["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube", "operation": "new"}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [30, 0, 0]}))["occurrence"].as_u64().unwrap();
    (s, [first, second])
}

/// A hinge: the design's own plate, 40 x 20 x 2 mm from the origin, and a leaf the same size in
/// component Leaf beyond it along Y, on revolute joint Hinge about their shared edge (along X at y 20,
/// z 0), at 0 as the design places it; and a drawing, open, with a top view of both at 1:1 on
/// (150, 150). The session, the view and the joint's id.
pub(crate) fn hinge_pair() -> (Session, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 2, "body_name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Leaf", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 2, "corner": [0, 20, 0], "body_name": "Leaf", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = json!({"occurrence": 0, "point": [0, 20, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "name": "Hinge", "a": 0, "b": "Leaf", "at": at}));
    let hinge = s.doc.assembly.joints.iter().find(|j| j.name == "Hinge").map(|j| j.id).unwrap();
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let p = json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [150, 150]});
    let view = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    (s, view, hinge)
}

/// A second component, so Exploded View can be made (it needs two): a 4 x 4 x 2 mm pin in component
/// Pin on the hinge's plate, inside the plate's outline from above, which no explode here moves.
pub(crate) fn add_a_pin(s: &mut Session) {
    run(s, "component.create", json!({"name": "Pin"}));
    run(s, "solid.box", json!({"length": 4, "width": 4, "height": 2, "corner": [18, 8, 2], "body_name": "Pin", "operation": "new"}));
    run(s, "component.activate", json!({"component": "root"}));
}

/// A block 100 x 50 x 20 mm along X, Y and Z from the origin, its length parameter `L`, with
/// configuration rows Default (as it is, the active row) and Long (`L` = 120 mm): the session and
/// Long's row id.
pub(crate) fn configured_block() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "100 mm"}));
    run(&mut s, "solid.box", json!({"length": "L", "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "config.configure", json!({"params": ["L"]}));
    let table = run(&mut s, "config.row", json!({"name": "Long", "values": {"L": "120 mm"}}));
    let long = table["rows"].as_array().and_then(|rows| rows.iter().find(|row| row["name"] == "Long")).and_then(|row| row["id"].as_u64());
    (s, long.unwrap())
}

/// [`front_and_top`]'s drawing of [`configured_block`], so each view is `L` / 2 wide on paper: the
/// session, the sheet, the two views and Long's row id.
pub(crate) fn configured_front_and_top() -> (Session, u64, [u64; 2], u64) {
    let (s, long) = configured_block();
    let (s, sheet, views) = front_and_top_of(s);
    (s, sheet, views, long)
}

/// Sheet `sheet` of the drawing open, built at once.
fn built(s: &Session, sheet: u64) -> SheetScene {
    let d = s.drawing("test").unwrap().clone();
    build(s, &d, sheet).unwrap()
}

/// The provider's scene of `sheet` once nothing is waiting, asked for as the window does: what it
/// shows, then a short piece of work, until there is none and no text waits for its font.
fn settled(s: &mut Session, sheet: u64) -> SheetView {
    let started = std::time::Instant::now();
    extract(s, sheet).unwrap();
    loop {
        let more = step(s);
        // Read after the step: its own read of a dimension can leave the dimension's text waiting.
        let answer = extract(s, sheet).unwrap();
        if !more && !answer.waiting_for_fonts {
            return answer;
        }
        assert!(started.elapsed().as_secs() < 120, "the sheet never settled");
        std::thread::yield_now();
    }
}

/// The scene as its JSON text: what byte for byte compares.
fn bytes(scene: &Scene) -> String {
    serde_json::to_string(scene).unwrap()
}

/// `record`'s title block text with no cells, in the built-in font: its labels only.
fn labels(record: &Sheet) -> Set {
    block_text(
        record,
        &Lettering {
            units: String::new(),
            length_format: Default::default(),
            show_units: false,
            alternate_unit: None,
            number: Default::default(),
            marker: solidcraft_doc::display_units::DecimalMarker::Point,
            language: String::new(),
            font: String::new(),
            text_direction: crate::drawing_dimension_paper::TextDirection::Aligned,
            text_height: solidcraft_doc::drawing::DEFAULT_TEXT_MM,
            ends: Vec::new(),
        },
        Default::default(),
        (&[], &[]),
        true,
    )
    .unwrap()
    .0
}

/// `group` without its text: a title block's lines and symbol, as its layout draws them.
fn without_text(group: &Group) -> Group {
    Group { items: group.items.iter().filter(|item| !matches!(item, Item::Text(_))).cloned().collect(), ..group.clone() }
}

fn border(s: &Session, sheet: u64) -> Vec<Group> {
    let d = s.drawing("test").unwrap();
    let record = d.sheets.iter().find(|x| x.id == sheet).unwrap();
    let mut groups = record.border.as_ref().unwrap().layout(&record.sheet).unwrap().paper(sheet);
    // The frame's labels follow the lines of the drawing border's group (#20121).
    groups[0].items.extend(labels(record).frame.into_iter().map(Item::Text));
    groups
}

/// The box round the ends of `group`'s stroke pieces, and how long they are in all.
fn reach(group: &Group) -> (Vec2, Vec2, f64) {
    let (mut lo, mut hi, mut length) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY), 0.0);
    for item in &group.items {
        let Item::Stroke { path, .. } = item else { continue };
        for seg in path {
            for p in [seg.start(), seg.end()] {
                lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            length += seg.length();
        }
    }
    (lo, hi, length)
}

/// Whether `a` and `b` are the same strokes in the same order, their pieces' ends within `tol`.
fn same_within(a: &Group, b: &Group, tol: f64) -> bool {
    let near = |s: &Seg2, t: &Seg2| s.start().dist(t.start()) <= tol && s.end().dist(t.end()) <= tol;
    a.items.len() == b.items.len()
        && a.items.iter().zip(&b.items).all(|pair| match pair {
            (Item::Stroke { path: p, closed: c, width_mm: w, .. }, Item::Stroke { path: q, closed: d, width_mm: v, .. }) => {
                c == d && w == v && p.len() == q.len() && p.iter().zip(q).all(|(s, t)| near(s, t))
            }
            _ => false,
        })
}

/// A real sheet editor under inch display units; command coordinates still mean paper mm.
fn stroke_editor() -> (Session, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":5,"body_name":"Source plate"}));
    run(&mut s, "document.units", json!({"units":"in"}));
    run(&mut s, "parameters.add", json!({"name":"Inset","expression":"1 in"}));
    let drawing = run(&mut s, "drawing.create", json!({"name":"Strokes","units":"in"}));
    let made = run(&mut s, "drawing.sketch.create", json!({"owner":drawing["sheets"][0]["id"]}));
    let owner = ids::decode(made["drawing"].as_str().unwrap()).unwrap();
    let sketch = ids::decode(made["sketch"].as_str().unwrap()).unwrap();
    (s, owner, sketch)
}

fn stroke_path(item: &Item) -> (&[Seg2], bool, f64) {
    let Item::Stroke { path, closed, width_mm, pattern: None } = item else { panic!("not a stroke: {item:?}") };
    (path, *closed, *width_mm)
}

/// A sheet sketch's lines are on the drawing's `sketch` layer (#25625): the line group's wide line
/// until the drawing sets a weight for it. `drawing.sketch.line_weight` puts the whole sketch, or
/// some of its curves, on another layer or at a width of their own; a curve's own choice wins, and
/// `null` follows the sketch again. Each change is one undo step; a finished sketch only.
#[test]
fn sheet_sketch_lines_take_the_sketch_layer_or_their_own_weight() {
    let (mut s, _, id) = stroke_editor();
    run(&mut s, "sketch.line", json!({"points":[[10,10],[60,10]],"infer":false}));
    run(&mut s, "sketch.line", json!({"points":[[10,20],[60,20]],"infer":false}));
    let sketch = ids::encode(id);
    let refusal = refused(&mut s, "drawing.sketch.line_weight", json!({"sketch": sketch, "line": "centre"}));
    assert!(refusal.contains("finish the sketch first"), "{refusal}");
    let reading = run(&mut s, "sketch.finish", json!({}));
    let curves: Vec<String> = reading["curves"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
    assert_eq!((curves.len(), &reading["weights"]), (2, &json!({})));
    let sheet = s.doc.drawings[0].sheets[0].id;
    let widths = |s: &Session| -> Vec<f64> {
        let scene = built(s, sheet).scene;
        let group = scene.groups.iter().find(|group| group.kind == ObjectKind::Sketch && group.object == id).unwrap().clone();
        group.items.iter().map(|item| stroke_path(item).2).collect()
    };
    assert_eq!(widths(&s), [0.5, 0.5], "the 0.5 group's wide line");
    run(&mut s, "drawing.set", json!({"line_weights": {"sketch": 0.7, "centre": 0.2}}));
    assert_eq!(widths(&s), [0.7, 0.7], "the drawing's sketch layer");
    let steps = s.undo.len();
    let reading = run(&mut s, "drawing.sketch.line_weight", json!({"sketch": sketch, "line": "centre"}));
    assert_eq!((&reading["weights"], s.undo.len()), (&json!({"line": "centre"}), steps + 1));
    assert_eq!(widths(&s), [0.2, 0.2], "the whole sketch on the centre layer");
    run(&mut s, "drawing.sketch.line_weight", json!({"sketch": sketch, "curves": [curves[1]], "line": "0.014 in"}));
    let own = widths(&s);
    assert!(own[0] == 0.2 && (own[1] - 0.3556).abs() < 1e-12, "{own:?}");
    run(&mut s, "drawing.sketch.line_weight", json!({"sketch": sketch, "curves": [curves[1]], "line": null}));
    run(&mut s, "drawing.sketch.line_weight", json!({"sketch": sketch, "line": null}));
    assert_eq!(widths(&s), [0.7, 0.7]);
    let steps = s.undo.len();
    run(&mut s, "drawing.sketch.line_weight", json!({"sketch": sketch, "line": null}));
    assert_eq!(s.undo.len(), steps, "no change, no undo step");
    for (bad, why) in [
        (json!({"sketch": sketch, "line": "border"}), "a line is one of visible"),
        (json!({"sketch": sketch, "line": 5}), "from 0.05 to 2.11 mm"),
        (json!({"sketch": sketch, "curves": ["nope"], "line": "centre"}), "the sketch has no curve `nope`"),
    ] {
        let refusal = refused(&mut s, "drawing.sketch.line_weight", bad.clone());
        assert!(refusal.contains(why), "{bad}: {refusal}");
    }
}

#[test]
fn sheet_sketch_strokes_keep_paper_coordinates_and_read_only_source() {
    let (mut s, owner, id) = stroke_editor();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[15,10],"p1":[55,30]}));
    run(&mut s, "sketch.line", json!({"points":[["Inset + 5","40"],["Inset + 20","40"]],"infer":false}));
    let before = s.doc.clone();
    let model = s.model.state();
    let history = (s.undo.len(), s.redo.len(), s.evaluations);
    let solved = s.doc.solve_sheet_sketch(owner, id).unwrap();
    let group = sketch::paper_group(&solved, 0.35).unwrap();
    assert_eq!((group.object, group.kind, group.items.len()), (id, ObjectKind::Sketch, 5));
    assert_eq!(group.kind.layer(), "SKETCH");
    let mut rectangle = group.clone();
    rectangle.items.truncate(4);
    let (lo, hi, perimeter) = reach(&rectangle);
    assert!(lo.dist(Vec2::new(15.0, 10.0)) < 1e-9 && hi.dist(Vec2::new(55.0, 30.0)) < 1e-9);
    assert!((perimeter - 120.0).abs() < 1e-9);
    let (line, closed, width) = stroke_path(&group.items[4]);
    assert!(!closed && width == 0.35 && line.len() == 1);
    assert!(line[0].start().dist(Vec2::new(30.4, 40.0)) < 1e-9);
    assert!(line[0].end().dist(Vec2::new(45.4, 40.0)) < 1e-9);
    assert!(Arc::ptr_eq(&before, &s.doc) && Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!((s.undo.len(), s.redo.len(), s.evaluations), history);
    assert_eq!(s.doc.drawing(owner).unwrap().sheet_sketch(id).unwrap().sketch, solved.sketch);

    // Reopening and solving through the same read-only boundary gives the same writer input.
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let again = sketch::paper_group(&reopened.solve_sheet_sketch(owner, id).unwrap(), 0.35).unwrap();
    assert_eq!(again, group);
    let scene = Scene::new(Vec2::new(420.0, 297.0), vec![group]);
    let svg = || solidcraft_io::paper::paper_svg(&scene.prepare().unwrap(), &NoPictures, DEFAULT_DPI).unwrap().0;
    assert_eq!(svg(), svg());
    assert!(String::from_utf8(svg()).unwrap().contains("data-kind=\"sketch\""));
}

#[test]
fn sheet_sketch_strokes_preserve_analytic_curves_and_clockwise_travel() {
    let (mut s, owner, id) = stroke_editor();
    for (cmd, params) in [
        ("sketch.line", json!({"points":[[5,5],[15,5]],"infer":false})),
        ("sketch.circle.center", json!({"center":[30,40],"radius":5})),
        ("sketch.arc.center_point", json!({"center":[30,40],"start":[35,40],"sweep":-90})),
        ("sketch.ellipse", json!({"center":[80,50],"major":[100,50],"minor_radius":10})),
        ("sketch.conic", json!({"start":[40,80],"end":[90,80],"apex":[65,105],"rho":0.4,"connect":false})),
    ] {
        run(&mut s, cmd, params);
    }
    let solved = s.doc.solve_sheet_sketch(owner, id).unwrap();
    let group = sketch::paper_group(&solved, 0.5).unwrap();
    assert_eq!(group.items.len(), 5);
    assert!(matches!(stroke_path(&group.items[0]).0, [Seg2::Line { .. }]));
    let (circle, closed, _) = stroke_path(&group.items[1]);
    assert!(closed && circle.len() == 1);
    for seg in circle {
        let Seg2::Arc { center, radius, sweep, .. } = seg else { panic!("sampled circle: {seg:?}") };
        assert_eq!((*center, *radius), (Vec2::new(30.0, 40.0), 5.0));
        assert!((sweep - std::f64::consts::TAU).abs() < 1e-12);
    }
    let (arc, closed, _) = stroke_path(&group.items[2]);
    let [Seg2::Arc { radius, sweep, .. }] = arc else { panic!("sampled arc: {arc:?}") };
    assert!(!closed && *radius == 5.0 && (*sweep + std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert!(arc[0].start().dist(Vec2::new(35.0, 40.0)) < 1e-9 && arc[0].end().dist(Vec2::new(30.0, 35.0)) < 1e-9);
    let (ellipse, closed, _) = stroke_path(&group.items[3]);
    assert!(closed && ellipse.len() == 4);
    for seg in ellipse {
        assert!(matches!(seg, Seg2::Conic { w, .. } if (*w - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-15));
        for t in [0.0, 0.2, 0.5, 0.8, 1.0] {
            let p = seg.point_at(t) - Vec2::new(80.0, 50.0);
            assert!((p.x * p.x / 400.0 + p.y * p.y / 100.0 - 1.0).abs() < 1e-12, "{p:?}");
        }
    }
    let (conic, closed, _) = stroke_path(&group.items[4]);
    let [Seg2::Conic { a, apex, b, w }] = conic else { panic!("sampled conic: {conic:?}") };
    assert!(!closed && (*w - 2.0 / 3.0).abs() < 1e-12);
    assert_eq!((*a, *apex, *b), (Vec2::new(40.0, 80.0), Vec2::new(65.0, 105.0), Vec2::new(90.0, 80.0)));
    assert!(conic[0].point_at(0.5).dist(Vec2::new(65.0, 90.0)) < 1e-9);
}

#[test]
fn sheet_sketch_strokes_keep_fit_periodic_and_quintic_splines_exact() {
    let (mut s, owner, id) = stroke_editor();
    run(&mut s, "sketch.spline.fit_point", json!({"points":[[10,10],[12,12],[14,10]],"connect":false}));
    run(&mut s, "sketch.spline.fit_point", json!({"points":[[80,30],[100,50],[120,30],[100,10]],"periodic":true,"connect":false}));
    let controls = [[140, 10], [150, 30], [160, 35], [170, 35], [180, 30], [190, 10]];
    run(&mut s, "sketch.spline.control_point_5", json!({"points":controls,"connect":false}));
    let group = sketch::paper_group(&s.doc.solve_sheet_sketch(owner, id).unwrap(), 0.5).unwrap();
    assert_eq!(group.items.len(), 3);
    let (fit, closed, _) = stroke_path(&group.items[0]);
    assert!(!closed && fit.len() == 2 && fit.iter().all(|seg| matches!(seg, Seg2::Cubic { .. })));
    let Seg2::Cubic { p0, p1, p2, p3 } = fit[0] else { panic!("lost cubic") };
    for (actual, expected) in [p0, p1, p2, p3].into_iter().zip([[10.0, 10.0], [10.0 + 2.0 / 3.0, 11.0], [10.0 + 4.0 / 3.0, 12.0], [12.0, 12.0]]) {
        assert!(actual.dist(Vec2::from(expected)) < 1e-9, "{actual:?} {expected:?}");
    }
    assert!(fit[0].point_at(0.5).dist(Vec2::new(11.0, 11.375)) < 1e-9);
    for (seg, a, b) in fit.iter().zip([[10.0, 10.0], [12.0, 12.0]]).zip([[12.0, 12.0], [14.0, 10.0]]).map(|((s, a), b)| (s, a, b)) {
        assert!(seg.start().dist(Vec2::from(a)) < 1e-9 && seg.end().dist(Vec2::from(b)) < 1e-9);
    }
    let (periodic, closed, _) = stroke_path(&group.items[1]);
    assert!(closed && periodic.len() == 4 && periodic.iter().all(|seg| matches!(seg, Seg2::Cubic { .. })));
    for i in 0..periodic.len() {
        let next = &periodic[(i + 1) % periodic.len()];
        assert!(periodic[i].end().dist(next.start()) < 1e-9);
        let end = periodic[i].derivatives(1.0, 2).unwrap();
        let start = next.derivatives(0.0, 2).unwrap();
        assert!(end[0].dist(start[0]) < 1e-8 && end[1].dist(start[1]) < 1e-8);
    }
    let (quintic, closed, _) = stroke_path(&group.items[2]);
    let [Seg2::Bezier { n: 5, p }] = quintic else { panic!("lost quintic: {quintic:?}") };
    assert!(!closed);
    for (actual, expected) in p.iter().zip(controls) {
        assert!(actual.dist(Vec2::new(expected[0] as f64, expected[1] as f64)) < 1e-9);
    }
}

#[test]
fn sheet_sketch_strokes_omit_construction_and_name_invalid_centerlines() {
    let (mut s, owner, id) = stroke_editor();
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,10]],"infer":false}));
    let mut solved = s.doc.solve_sheet_sketch(owner, id).unwrap();
    let curve = solved.sketch.curves[0].id.clone();
    let original = sketch::paper_group(&solved, 0.5).unwrap();
    solved.sketch.view.hide_grid = true;
    solved.sketch.view.no_snap = true;
    assert_eq!(sketch::paper_group(&solved, 0.5).unwrap(), original, "editor visibility is not print state");
    solved.sketch.curves[0].construction = true;
    solved.sketch.curves[0].infinite = true;
    assert!(sketch::paper_group(&solved, 0.5).unwrap().items.is_empty());
    solved.sketch.curves[0].infinite = false;
    assert!(sketch::paper_group(&solved, 0.5).unwrap().items.is_empty());
    for construction in [true, false] {
        solved.sketch.curves[0].construction = construction;
        solved.sketch.curves[0].centerline = true;
        if !construction {
            solved.sketch.curves[0].kind = solidcraft_sketch::CurveKind::Circle { c: 1, r: 10.0 };
        }
        let why = sketch::paper_group(&solved, 0.5).unwrap_err().to_string();
        assert!(
            why.contains(&ids::encode(owner)) && why.contains(&ids::encode(solved.sheet)) && why.contains(&ids::encode(id)) && why.contains(&curve),
            "{why}"
        );
        assert!(why.contains("centerline"), "{why}");
    }
}

#[test]
fn sheet_sketch_strokes_do_not_close_a_short_open_curve_by_tolerance() {
    let (mut s, owner, id) = stroke_editor();
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,10]],"infer":false}));
    let mut solved = s.doc.solve_sheet_sketch(owner, id).unwrap();
    solved.sketch.points[2].pos = solved.sketch.points[1].pos + Vec2::new(solidcraft_geom::EPS / 2.0, 0.0);
    let group = sketch::paper_group(&solved, 0.5).unwrap();
    let (path, closed, _) = stroke_path(&group.items[0]);
    assert!(!closed && path[0].start() != path[0].end());
    assert!(path[0].start().dist(path[0].end()) < solidcraft_geom::EPS);
}

#[test]
fn sheet_sketch_strokes_refuse_hostile_geometry_without_a_polyline_fallback() {
    use solidcraft_sketch::{CurveKind, SolveStatus};
    let (mut s, owner, id) = stroke_editor();
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,10]],"infer":false}));
    let original = s.doc.solve_sheet_sketch(owner, id).unwrap();
    for width in [0.0, -1.0, 10.0001, f64::NAN, f64::INFINITY] {
        assert!(sketch::paper_group(&original, width).is_err(), "width {width}");
    }
    let mut cases = Vec::new();
    let mut add = |change: fn(&mut solidcraft_doc::drawing::SolvedSheetSketch)| {
        let mut bad = original.clone();
        change(&mut bad);
        cases.push(bad);
    };
    add(|s| s.id = 0);
    add(|s| s.report.status = SolveStatus::Failed);
    add(|s| s.sketch.points[1].pos.x = f64::NAN);
    add(|s| s.sketch.points[1].pos.x = 100_001.0);
    add(|s| s.sketch.curves[0].kind = CurveKind::Line { a: 1, b: usize::MAX });
    add(|s| {
        s.sketch.curves[0].kind = CurveKind::Spline { pts: vec![1, 2], control: true, degree: 10, periodic: false, nurbs: None, handles: Vec::new() }
    });
    add(|s| s.sketch.curves[0].kind = CurveKind::Ellipse { c: 1, m: 1, r: 5.0 });
    add(|s| s.sketch.curves[0].kind = CurveKind::Conic { a: 1, b: 2, apex: 0, rho: 1.0 - 1e-10 });
    add(|s| s.sketch.curves[0].kind = CurveKind::Arc { c: 0, a: 1, b: 2 });
    add(|s| s.sketch.curves[0].infinite = true);
    add(|s| s.sketch.view.three_d = true);
    add(|s| s.sketch.curves[0].link = Some("unresolved".into()));
    add(|s| {
        s.sketch.equations.push(solidcraft_sketch::EquationCurve {
            curve: s.sketch.curves[0].id.clone(),
            x: None,
            y: "x".into(),
            z: None,
            start: "0".into(),
            end: "1".into(),
            tolerance: 0.01,
            variable_unit: Default::default(),
            radians_trig: false,
            units: None,
            coordinates: Default::default(),
        })
    });
    for bad in cases {
        let why = sketch::paper_group(&bad, 0.5).unwrap_err().to_string();
        assert!(why.contains("sheet sketch"), "{why}");
    }
    assert_eq!(sketch::paper_group(&original, 0.5).unwrap().items.len(), 1, "no partial output or mutation after errors");
}

#[test]
fn sheet_sketch_strokes_respect_the_exact_paper_record_limit() {
    use solidcraft_sketch::{CurveKind, Sketch};
    let (s, owner, id) = stroke_editor();
    let mut solved = s.doc.solve_sheet_sketch(owner, id).unwrap();
    let mut geometry = Sketch::new();
    let centre = geometry.add_point(Vec2::new(100.0, 100.0), None).unwrap();
    let major = geometry.add_point(Vec2::new(110.0, 100.0), None).unwrap();
    // 19,998 ellipse strokes at 5 records each, plus the group itself: 99,991.
    let ellipse = geometry.add_curve(CurveKind::Ellipse { c: centre, m: major, r: 5.0 }, None).unwrap();
    let template = geometry.curves[ellipse].clone();
    geometry.curves = (0..19_998).map(|i| solidcraft_sketch::Curve { id: format!("ellipse{i}"), ..template.clone() }).collect();
    let pts = (0..9).map(|i| geometry.add_point(Vec2::new(20.0 + i as f64, 20.0 + (i % 2) as f64), None).unwrap()).collect();
    geometry.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    solved.sketch = geometry;
    let full = sketch::paper_group(&solved, 0.5).unwrap();
    assert_eq!(full.records(), MAX_RECORDS, "eight cubic pieces plus their stroke consume the remaining nine records");
    solved.sketch.add_curve(CurveKind::Line { a: centre, b: major }, None).unwrap();
    let why = sketch::paper_group(&solved, 0.5).unwrap_err().to_string();
    assert!(why.contains(&MAX_RECORDS.to_string()), "{why}");
    assert_eq!(full.records(), MAX_RECORDS);
}

/// The scene is the sheet's three border groups as its layout draws them, byte for byte, then the
/// two views in id order: the front view round its 50 x 10 mm outline centred at (150, 150), 120 mm
/// of line in all, the top view round 50 x 25 mm centred at (150, 220), 150 mm. The command answers
/// the same scene, matching its schema, and the SVG writer takes it with the border's three groups
/// before the views'.
#[test]
fn a_sheet_is_its_border_then_its_views_by_id() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let SheetScene { scene, views, .. } = built(&s, sheet);
    let border = border(&s, sheet);
    assert_eq!(border.len(), 3);
    assert_eq!(serde_json::to_string(&scene.groups[..3]).unwrap(), serde_json::to_string(&border).unwrap());
    let order = if front < top { [front, top] } else { [top, front] };
    let tail: Vec<(u64, ObjectKind)> = scene.groups[3..].iter().map(|g| (g.object, g.kind)).collect();
    assert_eq!(tail, order.map(|id| (id, ObjectKind::View)));
    for (id, lo, hi, length) in [(front, [125.0, 145.0], [175.0, 155.0], 120.0), (top, [125.0, 207.5], [175.0, 232.5], 150.0)] {
        let (min, max, drawn) = reach(scene.groups.iter().find(|g| g.object == id).unwrap());
        assert!(min.dist(Vec2::from(lo)) < 1e-6 && max.dist(Vec2::from(hi)) < 1e-6 && (drawn - length).abs() < 1e-6, "{id}: {min:?} {max:?} {drawn}");
    }
    let statuses: Vec<(u64, Status)> = views.iter().map(|v| (v.view, v.status.clone())).collect();
    assert_eq!(statuses, order.map(|id| (id, Status::Drawn)));

    let reply = run(&mut s, CMD, json!({"sheet": "Sheet 1"}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!(reply["scene"], serde_json::to_value(&scene).unwrap());
    let replied: Vec<(Value, Value)> = reply["views"].as_array().unwrap().iter().map(|v| (v["view"].clone(), v["status"].clone())).collect();
    assert_eq!(replied, order.map(|id| (json!(ids::encode(id)), json!("drawn"))));

    let (svg, _) = solidcraft_io::paper::paper_svg(&scene.prepare().unwrap(), &NoPictures, DEFAULT_DPI).unwrap();
    let svg = String::from_utf8(svg).unwrap();
    let borders: Vec<usize> = svg.match_indices("data-kind=\"drawing_border\"").map(|(at, _)| at).collect();
    let first_view = svg.find("data-kind=\"view\"").unwrap();
    assert!(borders.len() == 3 && borders.iter().all(|at| *at < first_view), "{svg}");
}

/// Each view's group is the snapshot's for the same view, scale and centre: the same strokes in the
/// same order, their ends within rounding. The scene works a view's lines out centred on it and
/// then moves them; the snapshot maps them to the centre in one step.
#[test]
fn each_view_draws_as_its_snapshot_within_rounding() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let scene = built(&s, sheet).scene;
    // The snapshot works on the model, so with no drawing open.
    run(&mut s, "drawing.close", json!({}));
    for (id, named, at) in [(front, "front", [150.0, 150.0]), (top, "top", [150.0, 220.0])] {
        let v = run(&mut s, "drawing.view.snapshot", json!({"view": named, "scale": "1:2", "position_mm": at, "scene": true}));
        let snapped: Scene = serde_json::from_value(v["scene"].clone()).unwrap();
        let ours = scene.groups.iter().find(|g| g.object == id).unwrap();
        assert!(same_within(ours, &snapped.groups[0], 1e-9), "{id}: {ours:?} {:?}", snapped.groups[0]);
    }
}

/// A view of many lines is drawn whole, as its snapshot is: the block drilled with eight holes and
/// seen from above is its outline and the eight rims, some 30 records.
#[test]
fn a_view_of_many_lines_draws_as_its_snapshot() {
    let (mut s, sheet, [_, top]) = front_and_top();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    for i in 0..8 {
        let base = [12.5 + 25.0 * (i % 4) as f64, 12.5 + 25.0 * (i / 4) as f64, -1.0];
        run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 22, "base": base, "operation": "cut", "targets": ["Block"]}));
    }
    let v = run(&mut s, "drawing.view.snapshot", json!({"view": "top", "scale": "1:2", "position_mm": [150.0, 220.0], "scene": true}));
    let snapped: Scene = serde_json::from_value(v["scene"].clone()).unwrap();
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let scene = built(&s, sheet);
    let state = scene.views.iter().find(|v| v.view == top).unwrap();
    assert_eq!(state.status, Status::Drawn, "{state:?}");
    let ours = scene.scene.groups.iter().find(|g| g.object == top).unwrap();
    assert!(ours.records() > 20 && same_within(ours, &snapped.groups[0], 1e-9), "{ours:?} {:?}", snapped.groups[0]);
}

/// A sheet's title block is drawn last, over its views, as its layout draws it, the sheet its
/// object, and the command's reply still matches its schema. Taking it away is a new scene from the
/// provider, and projects no view again.
#[test]
fn a_sheets_title_block_is_drawn_after_its_views() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let block = solidcraft_geom::title_block::default_block();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": serde_json::to_value(&block).unwrap()}));
    let scene = built(&s, sheet).scene;
    let order = if front < top { [front, top] } else { [top, front] };
    let mut expected: Vec<(u64, ObjectKind)> = border(&s, sheet).iter().map(|g| (g.object, g.kind)).collect();
    expected.extend(order.map(|id| (id, ObjectKind::View)));
    expected.push((sheet, ObjectKind::TitleBlock));
    assert_eq!(scene.groups.iter().map(|g| (g.object, g.kind)).collect::<Vec<_>>(), expected);
    let d = s.drawing("test").unwrap();
    let record = d.sheets.iter().find(|x| x.id == sheet).unwrap();
    let placed = block.layout(&record.border.as_ref().unwrap().layout(&record.sheet).unwrap()).unwrap();
    let drawn = title_block_paper_in_line_group(&placed, sheet, Projection::Third, Some(LineGroup::DEFAULT));
    assert_eq!(serde_json::to_string(&without_text(scene.groups.last().unwrap())).unwrap(), serde_json::to_string(&drawn).unwrap());
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let before = settled(&mut s, sheet);
    assert_eq!(bytes(&before.scene), bytes(&scene));
    let projections = s.drawing_scenes.projections;
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": null}));
    let after = extract(&mut s, sheet).unwrap();
    assert!(after.generation > before.generation && after.scene.groups.iter().all(|g| g.kind != ObjectKind::TitleBlock));
    assert_eq!((after.stale.len(), s.drawing_scenes.projections), (0, projections));
}

/// The title block's symbol follows the drawing's projection: the first scene after a change of
/// projection already has the block drawn in it, while the projected view still waits to be drawn
/// again, and once it is, the scene is the one built at once.
#[test]
fn the_title_blocks_symbol_follows_the_drawings_projection() {
    let (mut s, sheet, _) = front_and_top();
    let block = solidcraft_geom::title_block::default_block();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": serde_json::to_value(&block).unwrap()}));
    let block_of = |s: &Session, projection: Projection| {
        let d = s.drawing("test").unwrap();
        let record = d.sheets.iter().find(|x| x.id == sheet).unwrap();
        let border = record.border.as_ref().unwrap().layout(&record.sheet).unwrap();
        serde_json::to_string(&title_block_paper_in_line_group(
            &record.title_block.as_ref().unwrap().layout(&border).unwrap(),
            sheet,
            projection,
            Some(LineGroup::DEFAULT),
        ))
        .unwrap()
    };
    let third = settled(&mut s, sheet);
    assert_eq!(serde_json::to_string(&without_text(third.scene.groups.last().unwrap())).unwrap(), block_of(&s, Projection::Third));
    run(&mut s, "drawing.set", json!({"projection": "first"}));
    let at_once = extract(&mut s, sheet).unwrap();
    assert!(at_once.generation > third.generation && !at_once.stale.is_empty());
    assert_eq!(serde_json::to_string(&without_text(at_once.scene.groups.last().unwrap())).unwrap(), block_of(&s, Projection::First));
    let first = settled(&mut s, sheet);
    assert_ne!(block_of(&s, Projection::First), block_of(&s, Projection::Third));
    assert_eq!(bytes(&first.scene), bytes(&built(&s, sheet).scene));
}

/// A sheet with no views is its border alone.
#[test]
fn a_sheet_with_no_views_is_its_border() {
    let (mut s, _, _) = front_and_top();
    let second = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].as_str().and_then(ids::decode).unwrap();
    let SheetScene { scene, views, .. } = built(&s, second);
    assert_eq!((serde_json::to_string(&scene.groups).unwrap(), views.len()), (serde_json::to_string(&border(&s, second)).unwrap(), 0));
}

/// The text a scene's border groups print, run by run.
fn frame_text(scene: &Scene) -> Vec<String> {
    let border = scene.groups.iter().filter(|group| group.kind == ObjectKind::DrawingBorder);
    border.flat_map(|group| group.items.iter()).filter_map(|item| if let Item::Text(run) = item { Some(run.text.clone()) } else { None }).collect()
}

/// A logo replaces the designation cell's text, while the separate duplicate designation in the
/// GOST frame still prints the drawing number: frame values never flow into title-block layout.
#[test]
fn a_logo_title_cell_does_not_receive_the_frame_designation() {
    let (mut s, sheet, _) = front_and_top();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "border": "gost", "title_block": "gost-form-1"}));
    let folder = crate::tests::Folder::new("gost-logo-title");
    let file = folder.path("logo.png");
    std::fs::write(&file, green_png()).unwrap();
    run(&mut s, "drawing.title_block.logo", json!({"cell": "identification_number", "file": file}));
    let read = run(&mut s, "drawing.inspect", json!({}));
    let number = read["sheets"][0]["frame_cells"].as_array().unwrap().iter().find(|field| field["name"] == "identification_number").unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!number.is_empty(), "the drawing number is the frame's automatic designation: {read}");
    let scene = settled(&mut s, sheet).scene;
    let printed = |kind| -> Vec<String> {
        scene
            .groups
            .iter()
            .filter(|group| group.kind == kind)
            .flat_map(|group| group.items.iter())
            .filter_map(|item| if let Item::Text(run) = item { Some(run.text.clone()) } else { None })
            .collect()
    };
    let frame = printed(ObjectKind::DrawingBorder);
    let block = printed(ObjectKind::TitleBlock);
    assert!(frame.contains(&number), "the frame still prints its own designation: {frame:?}");
    assert!(block.iter().filter(|text| *text == &number).count() <= 1, "the frame designation is never drawn in the title block: {block:?}");
    let cells = read["sheets"][0]["title_block_cells"].as_array().unwrap();
    assert!(cells.iter().all(|cell| cell["name"] != "identification_number"), "the logo cell draws no title-block value over it: {cells:?}");
}

/// A sheet's frame prints its zones' numbers and letters and its size as text of the border (#20121),
/// in a font the scene holds, on a scene that still validates; a border saved before, whose profile
/// asked for none, prints none.
#[test]
fn a_sheets_frame_prints_its_zone_labels_and_size() {
    let (mut s, sheet, _) = front_and_top();
    let SheetScene { scene, .. } = built(&s, sheet);
    scene.validate().unwrap();
    let mut texts = frame_text(&scene);
    texts.sort();
    // A3 flat: columns 1 to 8 above and below, rows A to F left and right, and the size.
    let mut expected: Vec<String> =
        ["1", "2", "3", "4", "5", "6", "7", "8"].iter().chain(&["A", "B", "C", "D", "E", "F"]).map(|t| t.to_string()).collect();
    expected = expected.iter().cloned().chain(expected.iter().cloned()).chain(["A3".to_string()]).collect();
    expected.sort();
    assert_eq!(texts, expected);
    assert!(!scene.fonts.is_empty());
    let mut d = (**s.drawing("test").unwrap()).clone();
    for record in &mut d.sheets {
        let record = Arc::make_mut(record);
        record.border = record.border.map(|border| DrawingBorderProfile { zone_labels: false, ..border });
    }
    s.doc_mut().put_drawing(Arc::new(d));
    let SheetScene { scene, .. } = built(&s, sheet);
    assert_eq!(frame_text(&scene), Vec::<String>::new());
}

#[test]
fn asme_sheet_zones_have_six_millimetre_labels() {
    for (paper, standard, expected_mm) in
        [("a3", None, 3.5), ("ansi_b", None, 3.5), ("ansi_b", Some("asme"), 6.0), ("a3", Some("asme"), 6.0), ("ansi_b", Some("iso"), 3.5)]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 20}));
        run(&mut s, "drawing.create", json!({"first_sheet_paper": {"size": {"standard": paper}}, "omit_first_sheet_title_block": true}));
        if let Some(standard) = standard {
            run(&mut s, "drawing.gdt.standard", json!({"standard": standard}));
        }
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        let scene = built(&s, sheet).scene;
        scene.validate().unwrap();
        assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&scene));

        let labels: Vec<_> = scene
            .groups
            .iter()
            .filter(|group| group.kind == ObjectKind::DrawingBorder)
            .flat_map(|group| &group.items)
            .filter_map(|item| match item {
                Item::Text(run) if run.text.len() == 1 => Some(run),
                _ => None,
            })
            .collect();
        assert!(labels.iter().any(|run| run.text == "A"), "{paper}: missing zone letter A");
        assert!(labels.iter().any(|run| run.text == "1"), "{paper}: missing zone number 1");
        for run in labels {
            let font = scene.fonts.iter().find(|font| font.id == run.font).unwrap();
            let height_mm = run.scale * f64::from(font.metrics.cap_height);
            assert!((height_mm - expected_mm).abs() < 1e-9, "{paper} zone {}: expected {expected_mm} mm, got {height_mm} mm", run.text);
        }
    }
}

/// `asme-zone-strip-0.69.0.sc` was saved by SolidCraft 0.69.0: an ANSI B landscape sheet
/// (431.8 x 279.4 mm) with the built-in border and title block, set to ASME. The file's border has
/// 10 mm margins, no filing margin and a 5 mm strip, so its drawing border is 10 mm in from the
/// paper on every side, with 3.5 mm zone labels. Opened, it stays there. A sheet added to it, and the saved
/// sheet once ASME is set again, get ASME's 10 mm strip and 6 mm labels: the grid border stays, so
/// the drawing border moves in by the 5 mm the strip gains.
#[test]
fn an_asme_drawing_saved_by_0_69_0_keeps_its_border_until_asme_is_set_again() {
    fn zones(s: &mut Session, sheet: u64) -> ([f64; 4], f64) {
        let d = s.drawing("test").unwrap();
        let record = d.sheets.iter().find(|r| r.id == sheet).unwrap();
        let room = d.sheet_drawing_space(record).unwrap();
        let scene = built(s, sheet).scene;
        let mut caps =
            scene.groups.iter().filter(|group| group.kind == ObjectKind::DrawingBorder).flat_map(|group| &group.items).filter_map(|item| {
                let Item::Text(run) = item else { return None };
                let font = scene.fonts.iter().find(|font| font.id == run.font)?;
                (run.text == "A").then(|| run.scale * f64::from(font.metrics.cap_height))
            });
        ([room.min.x, room.min.y, room.max.x, room.max.y], caps.next().unwrap())
    }
    let near = |got: ([f64; 4], f64), room: [f64; 4], cap: f64, what: &str| {
        assert!(got.0.iter().zip(room).all(|(g, w)| (g - w).abs() < 1e-9) && (got.1 - cap).abs() < 1e-9, "{what}: {got:?}");
    };
    let saved = [10.0, 10.0, 421.8, 269.4];
    let wide = [15.0, 15.0, 416.8, 264.4];

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/asme-zone-strip-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "drawing.open", json!({"drawing": "Saved ASME"}));
    let first = s.drawing("test").unwrap().sheets[0].id;
    near(zones(&mut s, first), saved, 3.5, "opened");
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(reopened.drawings[0].sheets[0].saved_zones, "saved again, it still keeps its border");

    run(&mut s, "drawing.sheet.add", json!({"size": {"standard": "ansi_b"}, "orientation": "landscape"}));
    let added = s.drawing("test").unwrap().sheets[1].id;
    near(zones(&mut s, added), wide, 6.0, "a new sheet");
    near(zones(&mut s, first), saved, 3.5, "the saved sheet beside it");

    let set = run(&mut s, "drawing.gdt.standard", json!({"standard": "asme"}));
    assert_eq!(set["changed"], true, "{set}");
    near(zones(&mut s, first), wide, 6.0, "ASME set again");
    run(&mut s, "edit.undo", json!({}));
    near(zones(&mut s, first), saved, 3.5, "undone");
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    near(zones(&mut s, first), wide, 6.0, "the ASME profile set");
}

/// `asme-tables-0.69.0.sc` was saved by SolidCraft 0.69.0: an ANSI B sheet (431.8 x 279.4 mm) and an
/// A3 sheet (420 x 297 mm), set to ASME, each with a parts list in the top right corner of its drawing
/// border and a revision table in the bottom left one. 0.69.0 lays them against a border 10 mm in from
/// the paper, and its drawing check lists nothing outside a sheet. Opened, the tables stay there. Once
/// ASME is set again the border moves in by the 5 mm its zone strip gains, and they go with it.
#[test]
fn the_tables_of_an_asme_drawing_saved_by_0_69_0_stay_where_they_were() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/asme-tables-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "drawing.open", json!({"drawing": "Saved ASME"}));
    // Each sheet's parts list, by its top right corner, then its revision table, by its bottom left one.
    let corners = |s: &mut Session| {
        [("2jhpm46189mzf", false), ("7cn5c88qkage4", true), ("a0014tccqws59", false), ("9xwcygnrayth4", true)].map(|(table, revisions)| {
            let shown = run(s, "drawing.table.inspect", json!({"table": table}));
            let [x0, y0, x1, y1]: [f64; 4] = serde_json::from_value(shown["outline_mm"].clone()).unwrap();
            if revisions { [x0, y0] } else { [x1, y1] }
        })
    };
    let near = |got: [[f64; 2]; 4], want: [[f64; 2]; 4], what: &str| {
        assert!(got.iter().flatten().zip(want.iter().flatten()).all(|(g, w)| (g - w).abs() < 1e-9), "{what}: {got:?}");
    };
    let saved = [[421.8, 269.4], [10.0, 10.0], [410.0, 287.0], [10.0, 10.0]];
    near(corners(&mut s), saved, "opened");
    let counts = run(&mut s, "drawing.check", json!({}))["counts"].clone();
    assert_eq!(counts, json!([{"count": 15, "kind": "empty_field"}, {"count": 2, "kind": "not_ballooned"}]), "as 0.69.0 counts them");

    run(&mut s, "drawing.gdt.standard", json!({"standard": "asme"}));
    near(corners(&mut s), [[416.8, 264.4], [15.0, 15.0], [405.0, 282.0], [15.0, 15.0]], "ASME set again");
    run(&mut s, "edit.undo", json!({}));
    near(corners(&mut s), saved, "undone");
}

/// A view in `visible_hidden` is drawn as its snapshot is, its hidden lines dashed under its outline,
/// and a sheet's provider sees the style's change as any other's: the last lines show until the view
/// is drawn again, and it ends at the built scene. The pocket is 40 x 10 mm into the back face, so
/// the front view has four hidden strokes.
#[test]
fn a_view_with_hidden_lines_draws_them_as_its_snapshot_does() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [30, 40, 5], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "drawing.open", json!({"drawing": drawing.clone()}));
    let outline = settled(&mut s, sheet);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "visible_hidden"}}));
    let waiting = extract(&mut s, sheet).unwrap();
    assert_eq!((waiting.stale.contains(&front), bytes(&waiting.scene)), (true, bytes(&outline.scene)));
    let scene = settled(&mut s, sheet).scene;
    assert_eq!(bytes(&scene), bytes(&built(&s, sheet).scene));
    let ours = scene.groups.iter().find(|g| g.object == front).unwrap().clone();
    let dashed = ours.items.iter().filter(|item| matches!(item, Item::Stroke { pattern: Some(_), .. })).count();
    assert_eq!(dashed, 4, "{ours:?}");
    run(&mut s, "drawing.close", json!({}));
    let v = run(
        &mut s,
        "drawing.view.snapshot",
        json!({"view": "front", "scale": "1:2", "position_mm": [150, 150], "scene": true, "visual_style": "visible_hidden"}),
    );
    let snapped: Scene = serde_json::from_value(v["scene"].clone()).unwrap();
    assert!(same_within(&ours, &snapped.groups[0], 1e-9), "{ours:?} {:?}", snapped.groups[0]);
}

/// A sheet's view draws each part's hidden lines by that part's own style. The reference part sits
/// 10 mm behind the model part and 10 mm to its right, so from the front the model hides part of it:
/// those lines are dashed when the reference style draws hidden lines, whatever the model's style,
/// and not when only the model's does (nothing of the model is hidden).
#[test]
fn a_sheets_view_dashes_each_parts_hidden_lines_by_its_own_style() {
    let mut design = Session::default();
    let mut part = |name: &str, body: &str| {
        let occurrence = run(&mut design, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap();
        run(&mut design, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": body, "operation": "new"}));
        run(&mut design, "component.activate", json!({"component": 0}));
        occurrence
    };
    part("Front", "BodyFront");
    let behind = part("Behind", "BodyBehind");
    run(&mut design, "occurrence.move", json!({"occurrence": behind, "translate": [10, 10, 0]}));
    run(&mut design, "occurrence.bom_type", json!({"occurrence": behind, "bom_type": "reference"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(design);
    let mut dashed = |display: &str, reference: &str| {
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": display, "reference_style": reference}}));
        let scene = settled(&mut s, sheet).scene;
        let ours = scene.groups.iter().find(|g| g.object == front).unwrap();
        ours.items.iter().filter(|item| matches!(item, Item::Stroke { pattern: Some(_), .. })).count()
    };
    assert!(dashed("visible", "visible_hidden") > 0);
    assert_eq!(dashed("visible_hidden", "visible"), 0);
    assert_eq!(dashed("visible", "visible"), 0);
}

/// A view in a style the paper scene can't draw yet fails with the snapshot's reason, and a view
/// with nothing to measure is a placeholder; each draws nothing, and the sheet's other views and
/// its border are drawn all the same. The command says why for each.
#[test]
fn a_view_that_cant_be_drawn_leaves_out_only_itself() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let status = |s: &Session, id: u64| built(s, sheet).views.into_iter().find(|v| v.view == id).map(|v| v.status);
    not_drawable_yet(&mut s, top);
    assert_eq!((status(&s, front), status(&s, top)), (Some(Status::Drawn), Some(Status::Failed(NOT_DRAWABLE_YET.into()))));
    let objects: Vec<u64> = built(&s, sheet).scene.groups.iter().map(|g| g.object).collect();
    assert_eq!(objects, [sheet, sheet, sheet, front]);
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let failed = reply["views"].as_array().unwrap().iter().find(|v| v["view"] == ids::encode(top)).unwrap().clone();
    assert_eq!((&failed["status"], failed["reason"].as_str()), (&json!("failed"), Some(NOT_DRAWABLE_YET)), "{reply}");
    // Past the walk limit the front view has nothing to measure.
    for level in 0..=MAX_PLACEMENT_DEPTH as u64 + 1 {
        nest(&mut s, level);
    }
    assert_eq!(status(&s, front), Some(Status::Placeholder(Unmeasured::PastWalkLimit)));
    assert_eq!(built(&s, sheet).scene.groups.len(), 3);
}

/// Neither the command nor the provider evaluates the model.
#[test]
fn drawing_a_sheet_evaluates_no_model() {
    let (mut s, sheet, _) = front_and_top();
    let before = s.evaluations;
    run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    settled(&mut s, sheet);
    assert_eq!(s.evaluations, before);
}

/// An unknown sheet and another drawing's sheet are refused, and so is a sheet with no drawing open.
#[test]
fn unknown_and_other_drawings_sheets_are_refused() {
    let (mut s, sheet, _) = front_and_top();
    let refused = |s: &mut Session, named: &str| s.execute(CMD, &json!({"sheet": named})).unwrap_err().to_string();
    assert!(refused(&mut s, "Sheet 9").contains("no sheet `Sheet 9`"));
    run(&mut s, "drawing.create", json!({"name": "Second"}));
    let first = ids::encode(sheet);
    assert!(refused(&mut s, &first).contains(&format!("no sheet `{first}`")));
    assert!(extract(&mut s, sheet).unwrap_err().to_string().contains("the drawing has no sheet"));
    run(&mut s, "drawing.close", json!({}));
    assert!(refused(&mut s, &first).contains("open a drawing first"));
    assert!(extract(&mut s, sheet).is_err() && !step(&mut s));
}

/// A new cache gives the border with both views out of date and draws nothing; each step draws one
/// view, in id order; once nothing is waiting the scene is the built one, byte for byte. The
/// generation goes up each time the scene changes, and only then.
#[test]
fn the_provider_draws_a_view_a_step_until_it_is_the_built_scene() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let order = if front < top { [front, top] } else { [top, front] };
    let whole = built(&s, sheet).scene;
    // The border's three groups with the font table their frame labels are set in (#20121).
    let mut border_scene = Scene::new(whole.size_mm, whole.groups[..3].to_vec());
    border_scene.add_fonts(whole.fonts.clone());
    let first = extract(&mut s, sheet).unwrap();
    assert_eq!((bytes(&first.scene), first.stale.as_slice(), first.views.len()), (bytes(&border_scene), &order[..], 0));
    let again = extract(&mut s, sheet).unwrap();
    assert!(Arc::ptr_eq(&again.scene, &first.scene) && again.generation == first.generation);
    assert_eq!(s.drawing_scenes.projections, 0);

    assert!(step(&mut s));
    let one = extract(&mut s, sheet).unwrap();
    let objects: Vec<u64> = one.scene.groups.iter().map(|g| g.object).collect();
    assert_eq!((objects, one.stale.as_slice()), (vec![sheet, sheet, sheet, order[0]], &order[1..]));
    assert!(one.generation > first.generation);
    assert!(!step(&mut s));
    let both = extract(&mut s, sheet).unwrap();
    assert_eq!((bytes(&both.scene), both.stale.len()), (bytes(&whole), 0));
    assert!(both.generation > one.generation);
    assert!(both.views.iter().all(|v| v.status == Status::Drawn) && both.views.len() == 2);
    assert!(!step(&mut s));
    assert_eq!((s.drawing_scenes.projections, extract(&mut s, sheet).unwrap().generation), (2, both.generation));
}

/// Moving a view moves its lines and projects nothing: the top view is lined up with the front
/// one, so both move 50 mm right, and the scene is the built one. Undoing the move projects nothing
/// either and gives back the scene before it, byte for byte.
#[test]
fn a_move_and_its_undo_project_nothing() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let before = settled(&mut s, sheet);
    let projections = s.drawing_scenes.projections;
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [200.0, 150.0]}}}));
    let after = extract(&mut s, sheet).unwrap();
    assert_eq!((after.stale.len(), s.drawing_scenes.projections), (0, projections));
    assert!(after.generation > before.generation);
    assert_eq!(bytes(&after.scene), bytes(&built(&s, sheet).scene));
    for (was, now) in before.scene.groups.iter().zip(&after.scene.groups).skip(3) {
        assert!(same_within(now, &moved(was, Vec2::new(50.0, 0.0)), 1e-9), "{now:?}");
    }
    run(&mut s, "edit.undo", json!({}));
    let undone = extract(&mut s, sheet).unwrap();
    assert_eq!((undone.stale.len(), s.drawing_scenes.projections), (0, projections));
    assert_eq!(bytes(&undone.scene), bytes(&before.scene));
}

/// The lines of view `id` on `sheet`, in paint order. A projected view that still shows its last
/// picture has the same text.
fn view_line_text(sheet: &SheetView, id: u64) -> String {
    let groups: Vec<_> = sheet.scene.groups.iter().filter(|group| group.object == id).collect();
    serde_json::to_string(&groups).unwrap_or_default()
}

/// The basis a projected view on `side` of `parent` resolves to, an aligned side or a pictorial corner.
fn beside_basis(parent: &Plane, side: &str, projection: Projection) -> Plane {
    let beside = match side {
        "left" => Beside::Side(ProjectedSide::Left),
        "right" => Beside::Side(ProjectedSide::Right),
        "above" => Beside::Side(ProjectedSide::Above),
        "below" => Beside::Side(ProjectedSide::Below),
        "above_right" => Beside::Diagonal(Diagonal::AboveRight),
        "above_left" => Beside::Diagonal(Diagonal::AboveLeft),
        "below_right" => Beside::Diagonal(Diagonal::BelowRight),
        "below_left" => Beside::Diagonal(Diagonal::BelowLeft),
        _ => panic!("unknown side {side}"),
    };
    beside.basis(parent, projection, Axonometry::Isometric).unwrap_or_else(|error| panic!("{side}: {error}"))
}

/// Changing the base view's orientation redraws every projected view: the four aligned sides and the
/// four pictorial corners. Each isometric corner, and an isometric view turned in the paper plane, is
/// a different projection of an asymmetric block, so a view that keeps its old lines has not followed
/// the base.
#[test]
fn projected_views_follow_every_base_orientation() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 25, "body_name": "Block"}));
    run(&mut s, "drawing.create", json!({}));
    let drawing = s.drawing("test").unwrap();
    let sheet = drawing.sheets[0].id;
    let base_name = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [180.0, 140.0]}))["view"].clone();
    let base = ids::decode(base_name.as_str().unwrap()).unwrap();
    let sides = ["left", "right", "above", "below", "above_right", "above_left", "below_right", "below_left"];
    let mut children = Vec::new();
    for side in sides {
        let mut params = json!({"parent": base_name, "side": side});
        // A pictorial view is placed apart. The aligned sides take their own place beside the base.
        if !matches!(side, "left" | "right" | "above" | "below") {
            let at = match side {
                "above_right" => [340.0, 230.0],
                "above_left" => [40.0, 230.0],
                "below_right" => [340.0, 40.0],
                _ => [40.0, 40.0],
            };
            params["place"] = json!({"at": at});
        }
        let made = run(&mut s, "drawing.view.projected", params);
        children.push((side, ids::decode(made["view"].as_str().unwrap()).unwrap()));
    }
    let front = settled(&mut s, sheet);
    assert!(front.views.iter().all(|view| view.status == Status::Drawn), "front: {:?}", front.views);
    let front_lines: Vec<_> = children.iter().map(|(_, id)| view_line_text(&front, *id)).collect();
    assert!(front_lines.iter().all(|lines| !lines.is_empty()));

    // Isometric corners, then the same corners turned in the paper plane. Each one folds every
    // side off the front view's axes, so none of those pictures may stay.
    let isometric = [
        json!("iso_front_right"),
        json!("iso_front_left"),
        json!("iso_back_right"),
        json!("iso_back_left"),
        serde_json::to_value(ViewDirection::rotated(NamedView::IsoFrontRight, 90.0)).unwrap(),
        serde_json::to_value(ViewDirection::rotated(NamedView::IsoBackLeft, 35.0)).unwrap(),
    ];
    let mut seen: Vec<Vec<String>> = Vec::new();
    for orientation in isometric {
        let projections = s.drawing_scenes.projections;
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(base), "set": {"view": orientation}}));
        let now = settled(&mut s, sheet);
        assert!(
            s.drawing_scenes.projections > projections,
            "{orientation}: changing the base drew no view again (projected views kept their last lines)"
        );
        assert!(now.stale.is_empty(), "{orientation}: still stale {:?}", now.stale);
        assert!(now.views.iter().all(|view| view.status == Status::Drawn), "{orientation}: {:?}", now.views);
        let drawing = s.drawing("test").unwrap();
        let parent = drawing.resolve_view(base).unwrap().basis;
        let mut lines = Vec::new();
        for (index, (side, id)) in children.iter().enumerate() {
            let got = drawing.resolve_view(*id).unwrap().basis;
            let expect = beside_basis(&parent, side, drawing.projection);
            assert_eq!((got.x, got.y), (expect.x, expect.y), "{orientation} {side}");
            let text = view_line_text(&now, *id);
            assert_ne!(text, front_lines[index], "{orientation} {side:?}: the view still shows the front projection");
            assert!(seen.iter().all(|earlier| earlier[index] != text), "{orientation} {side:?}: same lines as another isometric orientation");
            lines.push(text);
        }
        seen.push(lines);
    }
    // The six principal views still fold from the base, and front again is the picture we started with.
    for orientation in ["top", "bottom", "back", "left", "right", "front"] {
        let projections = s.drawing_scenes.projections;
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(base), "set": {"view": orientation}}));
        let now = settled(&mut s, sheet);
        assert!(s.drawing_scenes.projections > projections, "{orientation}: changing the base drew no view again");
        assert!(now.views.iter().all(|view| view.status == Status::Drawn), "{orientation}: {:?}", now.views);
        let drawing = s.drawing("test").unwrap();
        let parent = drawing.resolve_view(base).unwrap().basis;
        for (side_name, id) in &children {
            let got = drawing.resolve_view(*id).unwrap().basis;
            let expect = beside_basis(&parent, side_name, drawing.projection);
            assert_eq!((got.x, got.y), (expect.x, expect.y), "{orientation} {side_name}");
            if orientation == "front" {
                let index = children.iter().position(|(name, _)| *name == *side_name).unwrap();
                assert_eq!(view_line_text(&now, *id), front_lines[index], "front again draws the original {side_name} projection");
            }
        }
    }
}

/// A view's picture moves with its lines: its rectangle by exactly the offset, its pixels and
/// opacity as they were.
#[test]
fn a_moved_group_moves_its_picture() {
    let picture = |min: Vec2, max: Vec2| Item::Picture(Picture { source: 3, rect: Aabb2 { min, max }, opacity: 0.5, clip: None });
    let group = Group { object: 7, kind: ObjectKind::View, items: vec![picture(Vec2::new(1.0, 2.0), Vec2::new(11.0, 7.0))] };
    assert_eq!(moved(&group, Vec2::new(50.0, -2.0)).items, [picture(Vec2::new(51.0, 0.0), Vec2::new(61.0, 5.0))]);
}

/// A frustum (radius 10 below, 2.5 on top, 15 high) less a hole of 4 across along Y through x 6.5,
/// z 6, from #19751: its hidden lines hold pieces far shorter than a unit in the last place at the
/// sheet's 160 mm. Moved onto the sheet, such a piece's ends are one point. The front view draws at
/// 1:1 and 2:1.
#[test]
fn a_view_with_pieces_too_short_to_see_draws() {
    for scale in ["1:1", "2:1"] {
        let mut s = Session::default();
        run(&mut s, "solid.cone", json!({"radius": 10, "top_radius": 2.5, "height": 15, "body_name": "Cone"}));
        let hole = json!({"radius": 2, "height": 30, "base": [6.5, -15, 6], "axis": "Y", "operation": "cut", "targets": ["Cone"]});
        run(&mut s, "solid.cylinder", hole);
        run(&mut s, "drawing.create", json!({}));
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        let made = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "scale": scale, "position_mm": [150, 150]}));
        let view = ids::decode(made["view"].as_str().unwrap()).unwrap();
        settled(&mut s, sheet);
        let status = built(&s, sheet).views.into_iter().find(|v| v.view == view).map(|v| v.status);
        assert_eq!(status, Some(Status::Drawn), "at {scale}");
    }
}

/// A piece the shift onto the sheet leaves with its ends at one point is left out: from a stroke
/// (which still closes when it did), from a fill's loop, and a stroke of nothing else is left out
/// whole. The pieces left are moved exactly, and the scene takes the group.
#[test]
fn a_moved_group_leaves_out_a_piece_the_shift_makes_one_point() {
    let by = Vec2::new(150.0, 150.0);
    // 1e-14 is under half a unit in the last place at 160, so 160 + 1e-14 is 160.
    let (a, b, c) = (Vec2::new(10.0, -7.5), Vec2::new(10.0 + 1e-14, -7.5), Vec2::new(0.0, 0.0));
    let line = |a, b| Seg2::Line { a, b };
    let triangle = vec![line(c, a), line(a, b), line(b, c)];
    let stroke = |path: Vec<Seg2>, closed| Item::Stroke { path, closed, width_mm: 0.5, pattern: None };
    let fill = Item::Fill { region: Region2 { outer: Loop2 { segs: triangle.clone() }, holes: Vec::new() } };
    let items = vec![stroke(triangle.clone(), true), stroke(vec![line(a, b)], false), fill];
    let group = Group { object: 7, kind: ObjectKind::View, items };
    let placed = moved(&group, by);
    let shifted = |p: Vec2| p + by;
    let kept = vec![line(shifted(c), shifted(a)), line(shifted(b), shifted(c))];
    assert_eq!(placed.items, [stroke(kept.clone(), true), Item::Fill { region: Region2 { outer: Loop2 { segs: kept }, holes: Vec::new() } }]);
    assert_eq!(Scene::new(Vec2::new(420.0, 297.0), vec![placed]).validate(), Ok(()));
}

/// The shift leaves out a curve of any kind whose points it rounds to one point: a cubic, a conic
/// and a Bézier. A piece the scene refused before the shift, and one the shift takes past the
/// paper's 1e5 mm, stay for the scene to refuse and name.
#[test]
fn a_moved_group_leaves_out_a_curve_of_any_kind_the_shift_makes_one_point() {
    let by = Vec2::new(150.0, 150.0);
    let (a, b) = (Vec2::new(10.0, -7.5), Vec2::new(10.0 + 1e-14, -7.5));
    let mut controls = [a; cad_values::MAX_BEZIER_CTRL];
    controls[1] = b;
    let gone = [Seg2::Cubic { p0: a, p1: b, p2: a, p3: b }, Seg2::Conic { a, apex: b, b: a, w: 1.0 }, Seg2::Bezier { n: 4, p: controls }];
    let far = Seg2::Line { a, b: Vec2::new(99_990.0, -7.5) };
    let refused = Seg2::Line { a, b: Vec2::new(f64::NAN, -7.5) };
    for seg in gone {
        let group =
            Group { object: 7, kind: ObjectKind::View, items: vec![Item::Stroke { path: vec![seg], closed: false, width_mm: 0.5, pattern: None }] };
        assert_eq!(moved(&group, by).items, [], "{seg:?}");
    }
    for seg in [far, refused] {
        let group =
            Group { object: 7, kind: ObjectKind::View, items: vec![Item::Stroke { path: vec![seg], closed: false, width_mm: 0.5, pattern: None }] };
        assert_eq!(moved(&group, by).items.len(), 1, "{seg:?}");
    }
}

/// On a sheet whose pieces the paper scene all takes, moving a group is what it was before pieces
/// could be left out: every point plus the offset, byte for byte, for views, dimensions and the
/// border alike.
#[test]
fn a_moved_group_of_good_pieces_is_every_point_moved() {
    let (mut s, sheet, ..) = holed();
    let by = Vec2::new(20.0, -20.0);
    let scene = settled(&mut s, sheet).scene;
    let groups = scene.groups.iter().filter(|g| g.items.iter().any(|i| matches!(i, Item::Stroke { .. })));
    let mut strokes = 0;
    for group in groups {
        let segs = |path: &[Seg2]| path.iter().map(|seg| seg.mapped(|p| p + by, ArcMap::turn(0.0, false))).collect::<Vec<_>>();
        let every_point = group.items.iter().map(|item| match item {
            Item::Stroke { path, closed, width_mm, pattern } => {
                strokes += 1;
                Item::Stroke { path: segs(path), closed: *closed, width_mm: *width_mm, pattern: pattern.clone() }
            }
            Item::Fill { region } => Item::Fill {
                region: Region2 {
                    outer: Loop2 { segs: segs(&region.outer.segs) },
                    holes: region.holes.iter().map(|l| Loop2 { segs: segs(&l.segs) }).collect(),
                },
            },
            Item::Text(run) => Item::Text(TextRun { origin: run.origin + by, ..run.clone() }),
            Item::Picture(picture) => Item::Picture(Picture {
                rect: Aabb2 { min: picture.rect.min + by, max: picture.rect.max + by },
                clip: picture.clip.map(|clip| match clip {
                    Clip::Rect { min, max } => Clip::Rect { min: min + by, max: max + by },
                    Clip::Circle { center, radius } => Clip::Circle { center: center + by, radius },
                }),
                ..*picture
            }),
        });
        let every_point = Group { object: group.object, kind: group.kind, items: every_point.collect() };
        assert_eq!(bytes_of(&moved(group, by)), bytes_of(&every_point), "{:?}", group.kind);
    }
    assert!(strokes > 20, "{strokes} strokes: the border, the views and the dimension");
}

/// A view the sheet still can't take names the line it can't draw and what is wrong with it, and
/// suggests no scale: here an edge past the paper's 1e5 mm once moved to its centre.
#[test]
fn a_view_the_sheet_refuses_names_the_line() {
    let (s, ..) = front_and_top();
    let record = s.drawing("test").unwrap().sheets[0].clone();
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let stroke = |seg| Item::Stroke { path: vec![seg], closed: false, width_mm: 0.5, pattern: None };
    let items = vec![stroke(line([0.0, 0.0], [10.0, 0.0])), stroke(line([0.0, 0.0], [99_990.0, 0.0]))];
    let shown = Shown { index: 0, path: Vec::new(), body: "Block".into(), reference: false, edgeless: false };
    let owners = Owners {
        picture: None,
        picks: Default::default(),
        bodies: vec![shown],
        covered_edges: Vec::new(),
        items: vec![Some((0, Source::Edge { edge: 2, tangent: false })), Some((0, Source::Edge { edge: 5, tangent: false }))],
    };
    let drawn = Drawn {
        uncut_bodies: None,
        tessellation_failure: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        group: Some(Arc::new(Group { object: 7, kind: ObjectKind::View, items })),
        status: Status::Drawn,
        stats: None,
        boundary: None,
        plane_box: None,
        unbroken: None,
        frame: None,
        middle: Vec2::ZERO,
        owners: Some(Arc::new(owners)),
        why: None,
        chord_mm: None,
        fonts: Vec::new(),
        holes: Holes::default(),
        cuts_nothing: false,
    };
    let (_, states, ..) =
        assemble_for_test(&record, Projection::Third, &labels(&record), &[], &[], [(7, Vec2::new(150.0, 150.0), &drawn)].into_iter())
            .unwrap()
            .finish()
            .unwrap();
    let status = states.into_iter().find(|v| v.view == 7).map(|v| v.status);
    let why = "paper scene: non-finite or excessive coordinate";
    assert_eq!(status, Some(Status::Failed(format!("Block's edge 5 can't be drawn on the sheet: {why}"))));
}

/// After a model change (going back to a checkpoint taken before a tower was added) both views are
/// out of date and the last scene still shows. Each step draws one view from the model as it is
/// now, and a view listed as up to date always draws as the built scene does.
#[test]
fn after_a_model_change_the_last_scene_shows_until_its_views_are_drawn_again() {
    let (mut s, sheet, _) = front_and_top();
    let drawing = ids::encode(s.open_drawing.unwrap());
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let with_tower = settled(&mut s, sheet);
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    let projections = s.drawing_scenes.projections;
    let old = extract(&mut s, sheet).unwrap();
    assert_eq!((old.stale.len(), bytes(&old.scene), old.generation), (2, bytes(&with_tower.scene), with_tower.generation));
    let now = built(&s, sheet).scene;
    let group = |scene: &Scene, id: u64| {
        scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).map(|g| serde_json::to_string(g).unwrap())
    };
    loop {
        let more = step(&mut s);
        let mid = extract(&mut s, sheet).unwrap();
        for v in mid.views.iter().filter(|v| !mid.stale.contains(&v.view)) {
            assert_eq!(group(&mid.scene, v.view), group(&now, v.view), "{}", v.view);
        }
        if !more {
            break;
        }
    }
    let last = extract(&mut s, sheet).unwrap();
    assert_eq!((last.stale.len(), s.drawing_scenes.projections, bytes(&last.scene)), (0, projections + 2, bytes(&now)));
}

/// The faces a title block's text is set in are part of what its scene is assembled from: the same
/// face keeps the scene and its generation, and another face under the same family name, as when a
/// family is found after it wasn't, is another scene. The text is set once for each drawing and
/// model, not for each view drawn (#4890 F5).
#[test]
fn a_scene_is_for_the_faces_its_title_blocks_text_is_set_in() {
    let (mut s, sheet, _) = front_and_top();
    let block = solidcraft_geom::title_block::default_block();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": serde_json::to_value(&block).unwrap()}));
    let again = |s: &mut Session| {
        let d = (**s.drawing("test").unwrap()).clone();
        s.doc_mut().put_drawing(Arc::new(d));
        extract(s, sheet).unwrap()
    };
    let text = |s: &Session| s.drawing_scenes.last.as_ref().unwrap().text.clone();
    extract(&mut s, sheet).unwrap();
    let laid = text(&s);
    let first = settled(&mut s, sheet);
    assert!(Arc::ptr_eq(&laid, &text(&s)), "the views drawn set no text");
    let faces: Vec<[u8; 32]> = first.scene.fonts.iter().map(|font| font.id).collect();
    assert!(!faces.is_empty());
    assert_eq!(laid.faces(), faces);
    assert_eq!(again(&mut s).generation, first.generation, "the same face");
    assert!(!Arc::ptr_eq(&laid, &text(&s)), "set again for the new drawing");

    // Another face under the same family name.
    let last = s.drawing_scenes.last.as_mut().unwrap();
    let mut planted = (*last.text).clone();
    planted.fonts[0].id = [9; 32];
    last.text = Arc::new(planted);
    let other = again(&mut s);
    assert!(other.generation > first.generation, "another face");
    assert_eq!(bytes(&other.scene), bytes(&built(&s, sheet).scene));

    // A family with no face is set in the built-in font, so it is the same scene, until it's found.
    run(&mut s, "drawing.set", json!({"font": "No Such Family"}));
    let missing = extract(&mut s, sheet).unwrap();
    assert_eq!(missing.generation, other.generation);
    assert_eq!(missing.scene.fonts, other.scene.fonts);
}

/// A title block's text is set for the sheet asked for and the model as it is, whichever was last
/// (#4890 F5).
#[test]
fn a_title_blocks_text_follows_its_sheet_and_the_model() {
    use solidcraft_geom::cell::{Content, Format, Part, Source};
    use solidcraft_geom::title_block::CellKind;
    let (mut s, first, _) = front_and_top();
    let drawing = ids::encode(s.open_drawing.unwrap());
    let source = s.drawing("test").unwrap().sources[0].id;
    // Steel from the start: without a material there is no mass to read, before or after.
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let second = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].as_str().and_then(ids::decode).unwrap();
    let mut block = solidcraft_geom::title_block::default_block();
    let mass = block.cells.iter_mut().find_map(|c| if let CellKind::Text(text) = &mut c.kind { Some(text) } else { None }).unwrap();
    mass.content = Content(vec![Part::Field { source: Source::Component, key: "mass".into(), format: Format::default() }]);
    let block = serde_json::to_value(&block).unwrap();
    let documents = json!({"source": ids::encode(source), "component": 0});
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(first), "title_block": block, "documents": documents}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(second), "title_block": block, "title_block_overrides": {"title": "Second"}}));
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new_body"}));
    run(&mut s, "material.assign", json!({"bodies": ["Tower"], "material": "Steel"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));

    // Back and forth between the sheets, each is its own.
    for sheet in [first, second, first] {
        assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene), "{sheet}");
    }
    let shown = |s: &Session| s.drawing_scenes.last.as_ref().unwrap().cells.clone();
    let with_tower = shown(&s);
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    assert_eq!(bytes(&settled(&mut s, first).scene), bytes(&built(&s, first).scene));
    assert_ne!(shown(&s), with_tower, "the mass read from the model as it is");
    for cells in [shown(&s), with_tower] {
        assert!(cells.0.iter().any(|cell| cell.text.ends_with("kg")), "a mass both times: {:?}", cells.0.iter().map(|c| &c.text).collect::<Vec<_>>());
    }
}

#[test]
fn a_title_block_reads_name_split_properties_through_rename_undo_and_reopen() {
    use solidcraft_geom::cell::{Content, Format, Part, Source};
    use solidcraft_geom::title_block::CellKind;

    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name": "C2600101_Housing"}))["component"].clone();
    run(&mut s, "solid.box", json!({"length": 60, "width": 35, "height": 8}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "drawing.create", json!({}));
    let drawing = s.open_drawing.unwrap();
    let record = s.drawing("test").unwrap();
    let (sheet, source) = (record.sheets[0].id, record.sources[0].id);
    let mut block = solidcraft_geom::title_block::iso_7200_block();
    for (cell, property) in [("identification_number", "Num"), ("title", "Name")] {
        let cell = block.cells.iter_mut().find(|c| c.name == cell).unwrap();
        let CellKind::Text(text) = &mut cell.kind else { panic!("expected a text cell") };
        text.content = Content(vec![Part::Field { source: Source::Component, key: format!("properties.{property}"), format: Format::default() }]);
    }
    let documents = json!({"source": ids::encode(source), "component": component});
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block, "documents": documents}));
    let shown = |s: &mut Session, expected| {
        let scene = settled(s, sheet);
        assert_eq!(bytes(&scene.scene), bytes(&built(s, sheet).scene));
        let cells = &s.drawing_scenes.last.as_ref().unwrap().cells.0;
        let read = |name| cells.iter().find(|cell| cell.name == name).unwrap().text.as_str();
        assert_eq!([read("identification_number"), read("title")], expected);
    };
    shown(&mut s, ["", ""]);

    let rule = json!({"separator": "_", "left_property": "Num", "right_property": "Name"});
    in_the_model(&mut s, "component.metadata.set", json!({"component": component, "name_split": rule}));
    shown(&mut s, ["C2600101", "Housing"]);
    in_the_model(&mut s, "component.metadata.set", json!({"component": component, "properties": {"Num": "MANUAL"}}));
    shown(&mut s, ["MANUAL", "Housing"]);

    let undo_before_rename = s.undo.len();
    in_the_model(&mut s, "component.rename", json!({"component": component, "name": "C2600102_Lid_Assembly"}));
    assert_eq!(s.undo.len(), undo_before_rename + 1);
    shown(&mut s, ["MANUAL", "Lid_Assembly"]);
    in_the_model(&mut s, "edit.undo", json!({}));
    shown(&mut s, ["MANUAL", "Housing"]);
    in_the_model(&mut s, "edit.redo", json!({}));
    shown(&mut s, ["MANUAL", "Lid_Assembly"]);
    let mut s = reopened(&mut s, drawing, "derived-title.sc");
    shown(&mut s, ["MANUAL", "Lid_Assembly"]);

    in_the_model(&mut s, "component.metadata.set", json!({"component": component, "properties": {"Num": null}}));
    shown(&mut s, ["C2600102", "Lid_Assembly"]);
    in_the_model(&mut s, "component.rename", json!({"component": component, "name": "Unsplit"}));
    shown(&mut s, ["", ""]);
    in_the_model(&mut s, "edit.undo", json!({}));
    shown(&mut s, ["C2600102", "Lid_Assembly"]);
    in_the_model(&mut s, "component.metadata.set", json!({"component": component, "name_split": null}));
    shown(&mut s, ["", ""]);
}

/// A pick that follows the pointer reads the sheet as it shows, drawing nothing: with the views out
/// of date after a change to the model it finds no line and draws no view, while a click's pick
/// draws them first and finds the line.
#[test]
fn a_line_picked_under_the_pointer_draws_no_view() {
    let (mut s, sheet, [front, _]) = front_and_top();
    settled(&mut s, sheet);
    let d = s.drawing("test").unwrap().clone();
    let centre = super::views_on(&s, &d, sheet).unwrap().into_iter().find(|(id, ..)| *id == front).map(|(.., c)| c).unwrap();
    assert!(line_shown_at(&mut s, sheet, centre, 50.0).unwrap().is_some(), "a drawn view's line is found as it shows");
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 200, 0], "operation": "new"}));
    let projections = s.drawing_scenes.projections;
    assert!(line_shown_at(&mut s, sheet, centre, 50.0).unwrap().is_none(), "a view out of date has no lines yet");
    assert_eq!(s.drawing_scenes.projections, projections, "following the pointer draws no view");
    assert!(!extract(&mut s, sheet).unwrap().stale.is_empty());
    assert!(line_at(&mut s, sheet, centre, 50.0).unwrap().is_some(), "a click draws the view first");
    assert!(s.drawing_scenes.projections > projections);
    // A drawing held until it is updated keeps the lines it shows, for a click and under the
    // pointer alike, as nothing will draw it meanwhile.
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    settled(&mut s, sheet);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [300, 200, 0], "operation": "new"}));
    let d = s.drawing("test").unwrap().clone();
    assert!(super::held(&s, &d), "the test needs a held drawing");
    assert!(line_shown_at(&mut s, sheet, centre, 50.0).unwrap().is_some(), "held: the line it shows, under the pointer");
    assert!(line_at(&mut s, sheet, centre, 50.0).unwrap().is_some(), "held: the line it shows, for a click");
    // Updating the held drawing draws its views again: the sheet's drawn serial moves, so a line
    // picked before it is picked again.
    let before = drawn_serial(&s);
    run(&mut s, "drawing.update", json!({}));
    settled(&mut s, sheet);
    assert_ne!(drawn_serial(&s), before, "a view drawn again moves the serial");
}

/// A drawn view has lines a click can pick. The same view shaded with no edges has none, as its
/// picture draws it, and nor has a view the sheet never drew: what a tool says when a click there
/// picks nothing.
#[test]
fn a_view_shaded_with_no_edges_has_no_lines_to_pick() {
    let (mut s, sheet, [front, _]) = front_and_top();
    settled(&mut s, sheet);
    assert!(has_pickable_lines(&s, front), "a drawn view's edges can be picked");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "shaded"}}));
    settled(&mut s, sheet);
    assert!(!has_pickable_lines(&s, front), "a view shaded with no edges has only its picture");
    assert!(!has_pickable_lines(&s, u64::MAX), "nor has a view the sheet never drew");
}

/// A picked line says how far its view is turned on the sheet, as the line is drawn (#27445): a
/// dimension's direction is read on the view's own axes, so a Dimension tool turns the line back.
#[test]
fn a_picked_line_says_its_views_turn() {
    use crate::drawing_dimension_paper::Turn;
    let (mut s, sheet, [front, _]) = front_and_top();
    let d = s.drawing("test").unwrap().clone();
    let centre = super::views_on(&s, &d, sheet).unwrap().into_iter().find(|(id, ..)| *id == front).map(|(.., c)| c).unwrap();
    for turn in [0.0, 30.0, 90.0] {
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"rotation": turn}}));
        let hit = line_at(&mut s, sheet, centre, 50.0).unwrap().unwrap();
        assert_eq!((hit.view, hit.turn), (front, Turn::of(turn)));
        let Some(Seg2::Line { a, b }) = hit.path.first().copied() else { panic!("a straight edge: {:?}", hit.path) };
        let run = hit.turn.back(b) - hit.turn.back(a);
        assert!(run.x.abs() < 1e-9 || run.y.abs() < 1e-9, "turned {turn}: the box's edge is along the view's own axes: {run:?}");
    }
}

/// The window's sheet never waits for the search for a font to fall back to: a title block text in
/// a script the drawing's font lacks is off the sheet until the search answers, `step` says there
/// is more to do though no view is waiting, and the settled sheet is the one `build` gives (which
/// waits). The character is this test's alone, so no other test has searched for it first.
#[test]
fn a_title_blocks_text_waits_for_its_font_off_the_windows_thread() {
    let (mut s, sheet, _) = front_and_top();
    let block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block}));
    settled(&mut s, sheet);
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block_overrides": {"title": "Plate \u{30fa}"}}));
    let waiting = extract(&mut s, sheet).unwrap();
    assert!(s.drawing_scenes.last.as_ref().unwrap().pending, "the window's sheet asked, not waited");
    assert!(waiting.waiting_for_fonts, "the answer says its text is waiting");
    // No view is out of date: text alone is no work for a step, so a caller that steps until
    // there's nothing left (a line pick does) never waits for the search.
    assert!(!step(&mut s), "a step has nothing to do for text");
    assert!(line_at(&mut s, sheet, Vec2::new(150.0, 150.0), 1.0).is_ok());
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
    assert!(!s.drawing_scenes.last.as_ref().unwrap().pending);
}

/// A dimension's number in a script the drawing's font lacks is read again until the search for its
/// font answers, then drawn as `build` draws it. The character is this test's alone.
#[test]
fn a_dimensions_text_waits_for_its_font_off_the_windows_thread() {
    let (mut s, sheet, [front, _]) = front_and_top();
    settled(&mut s, sheet);
    let p = json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}});
    let added = run(&mut s, "drawing.dimension.add", p)["dimension"].as_str().and_then(ids::decode).unwrap();
    // The search's answer for this character is held back until the reads below have been made, so
    // they see the text waiting however fast the search thread is.
    let hold = solidcraft_sketch::fallback::gate::hold('\u{30f7}');
    // Its text through edit, which lays nothing out: add asks for a font itself (it never waits), and
    // the read this test watches must be the first to ask.
    run(&mut s, "drawing.dimension.edit", json!({"dimension": ids::encode(added), "set": {"override_text": "\u{30f7} 100"}}));
    extract(&mut s, sheet).unwrap();
    step(&mut s);
    assert!(s.drawing_scenes.dimensions[&added].drawn.pending, "the window's sheet asked, not waited");
    let first = extract(&mut s, sheet).unwrap();
    assert!(first.waiting_for_fonts, "the answer says its text is waiting");
    assert!(!step(&mut s), "it is read again by extract, not by a step");
    // Still waiting, nothing changed: the sheet isn't put together again.
    let again = extract(&mut s, sheet).unwrap();
    assert!(again.waiting_for_fonts, "the answer is held back, so the text still waits");
    assert_eq!(again.generation, first.generation);
    drop(hold);
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
    assert!(!s.drawing_scenes.dimensions[&added].drawn.pending);
}

/// A drawing's text height is part of what its dimensions are drawn in: changing it draws the
/// sheet's dimensions again instead of keeping the text drawn before.
#[test]
fn changing_the_text_height_draws_the_dimensions_again() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let p = json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}});
    run(&mut s, "drawing.dimension.add", p);
    let usual = settled(&mut s, sheet);
    run(&mut s, "drawing.set", json!({"text_height": 7.0}));
    let taller = settled(&mut s, sheet);
    assert_eq!(bytes(&taller.scene), bytes(&built(&s, sheet).scene), "as a fresh sheet draws it");
    assert_ne!(bytes(&taller.scene), bytes(&usual.scene), "the sheet was drawn again");
}

/// Another date format sets the title block's date again and no dimension (#22084), as none shows a
/// date; another language sets them again.
#[test]
fn changing_the_date_format_draws_no_dimension_again() {
    use crate::drawing_dimension_paper::dimension_texts;
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}}));
    settled(&mut s, sheet);
    dimension_texts::take();
    run(&mut s, "drawing.set", json!({"dates": "day_month_year_dot"}));
    settled(&mut s, sheet);
    assert_eq!(dimension_texts::take(), 0);
    run(&mut s, "drawing.set", json!({"language": "de"}));
    settled(&mut s, sheet);
    assert!(dimension_texts::take() > 0);
}

/// A drawing's length format is part of what its dimensions are drawn in: changing it draws the
/// sheet's dimensions again, as a change of units does, instead of keeping the numbers drawn before.
/// 100 mm is 3.94 in as a decimal and 3 15/16 in as sixteenths.
#[test]
fn changing_the_length_format_draws_the_dimensions_again() {
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.set", json!({"units": "in"}));
    let p = json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}});
    let added = run(&mut s, "drawing.dimension.add", p)["dimension"].as_str().and_then(ids::decode).unwrap();
    let text = |s: &mut Session| run(s, "drawing.dimension.inspect", json!({"dimension": ids::encode(added)}))["text"].as_str().map(str::to_owned);
    let decimal = settled(&mut s, sheet);
    assert_eq!(text(&mut s).as_deref(), Some("3.94"));
    run(&mut s, "drawing.set", json!({"length_format": "fractional_inch"}));
    let fractional = settled(&mut s, sheet);
    assert_eq!(text(&mut s).as_deref(), Some("3 15/16"));
    assert_ne!(bytes(&fractional.scene), bytes(&decimal.scene), "the sheet was drawn again");
    assert_eq!(bytes(&fractional.scene), bytes(&built(&s, sheet).scene), "as a fresh sheet draws it");
    run(&mut s, "drawing.set", json!({"length_format": "decimal"}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&decimal.scene), "and back");
}

/// #27833: a dimension can write its length in a format of its own, over the drawing's: on a
/// drawing in sixteenths, one dimension reads 4-place decimals while another keeps the fraction,
/// and on a decimal drawing a dimension can read in fractions. The sheet draws what each reads, the
/// format is saved with the dimension, `null` follows the drawing again, and a format the
/// dimension can't write is refused with nothing changed. 100 mm is 3.9370 in, 3 15/16 in sixteenths
/// and 4 in halves.
#[test]
fn a_dimension_writes_its_length_in_a_format_of_its_own() {
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.set", json!({"units": "in", "length_format": "fractional_inch"}));
    let length = json!({"length": {"edge": [50, 0, 20]}});
    let add = |s: &mut Session, extra: Value| {
        let mut p = json!({"view": ids::encode(front), "kind": length.clone()});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        run(s, "drawing.dimension.add", p)["dimension"].as_str().and_then(ids::decode).unwrap()
    };
    let text =
        |s: &mut Session, id: u64| run(s, "drawing.dimension.inspect", json!({"dimension": ids::encode(id)}))["text"].as_str().map(str::to_owned);
    let follows = add(&mut s, json!({"offset_mm": 10}));
    let own = add(&mut s, json!({"offset_mm": 20, "length_format": "decimal", "decimals": 4}));
    assert_eq!(text(&mut s, follows).as_deref(), Some("3 15/16"), "the drawing's sixteenths");
    assert_eq!(text(&mut s, own).as_deref(), Some("3.9370"), "its own decimals");
    let both = settled(&mut s, sheet);
    assert_eq!(bytes(&both.scene), bytes(&built(&s, sheet).scene), "as a fresh sheet draws it");
    let format = |s: &Session, id: u64| s.drawing("test").ok().and_then(|d| d.dimension(id)).map(|d| d.length_format);
    assert_eq!(format(&s, follows), Some(None), "nothing saved for one that follows the drawing");
    assert_eq!(format(&s, own), Some(Some(LengthFormat::Decimal)));

    // Saved with the dimension, and read back so.
    let drawing = s.open_drawing.unwrap();
    let mut opened = reopened(&mut s, drawing, "dimension-length-format.sc");
    assert_eq!((text(&mut opened, follows).as_deref(), text(&mut opened, own).as_deref()), (Some("3 15/16"), Some("3.9370")));

    // A fraction alone changes the fraction of a dimension written in one, here the drawing's.
    let edit = |s: &mut Session, id: u64, set: Value| run(s, "drawing.dimension.edit", json!({"dimension": ids::encode(id), "set": set}));
    assert_eq!(edit(&mut s, follows, json!({"fraction_denominator": 2}))["changed"], json!(["length_format"]));
    assert_eq!(format(&s, follows), Some(Some(LengthFormat::FractionalInch { denominator: 2 })));
    assert_eq!(text(&mut s, follows).as_deref(), Some("4"));
    edit(&mut s, follows, json!({"length_format": null}));
    assert_eq!((format(&s, follows), text(&mut s, follows).as_deref()), (Some(None), Some("3 15/16")), "the drawing's again");

    // Refused with nothing changed: a fraction it can't round to, a fraction on a decimal, a
    // fraction alone on one written as a decimal, a fraction with `null`, and an unknown format.
    let (steps, before) = (s.undo.len(), s.doc.clone());
    for (set, why) in [
        (json!({"length_format": "fractional_inch", "fraction_denominator": 12}), "1/2, 1/4"),
        (json!({"length_format": "decimal", "fraction_denominator": 8}), "goes with"),
        (json!({"fraction_denominator": 8}), "needs length_format fractional_inch"),
        (json!({"length_format": null, "fraction_denominator": 8}), "goes with"),
        (json!({"length_format": "thirds"}), "decimal or fractional_inch"),
    ] {
        let e = s.execute("drawing.dimension.edit", &json!({"dimension": ids::encode(own), "set": set.clone()})).unwrap_err().to_string();
        assert!(e.contains(why), "{set}: {e}");
        assert!(Arc::ptr_eq(&s.doc, &before) && s.undo.len() == steps, "{set}: nothing changed");
    }
    let e = s
        .execute("drawing.dimension.add", &json!({"view": ids::encode(front), "kind": length.clone(), "fraction_denominator": 128}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("1/2, 1/4"), "{e}");

    // On a decimal drawing, a dimension can read in fractions of its own.
    run(&mut s, "drawing.set", json!({"length_format": "decimal"}));
    assert_eq!(text(&mut s, follows).as_deref(), Some("3.94"));
    let fraction = add(&mut s, json!({"offset_mm": 30, "length_format": "fractional_inch"}));
    assert_eq!(format(&s, fraction), Some(Some(LengthFormat::FractionalInch { denominator: 16 })), "16 unless told");
    assert_eq!(text(&mut s, fraction).as_deref(), Some("3 15/16"));
}

/// A length written as a fraction is checked against its tolerance from the fraction it shows, not
/// from a decimal it doesn't (#27833). 100 mm is 3.937 in: at sixteenths it reads 3 15/16 (3.9375,
/// 0.0005 off), so ±0.001 in holds it, though 3.94 at 2 decimals would not; at halves it reads 4
/// (0.063 off), so ±0.01 in doesn't, though 3.94 would. A decimal dimension warns as before.
#[test]
fn a_fractions_tolerance_is_checked_from_the_fraction_it_shows() {
    const OUTSIDE: &str = "rounding the dimension value puts the unrounded measurement outside its tolerance";
    let (mut s, _, [front, _]) = front_and_top();
    run(&mut s, "drawing.set", json!({"units": "in", "length_format": "fractional_inch"}));
    let add = |s: &mut Session, offset: f64, extra: Value| {
        let mut p = json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}, "offset_mm": offset});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        run(s, "drawing.dimension.add", p)["dimension"].as_str().and_then(ids::decode).unwrap()
    };
    let read = |s: &mut Session, id: u64| {
        let r = run(s, "drawing.dimension.inspect", json!({"dimension": ids::encode(id)}));
        let warned = r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str() == Some(OUTSIDE)));
        (r["text"].as_str().map(str::to_owned), warned)
    };
    let tight = json!({"plus": 0.001, "minus": 0.001});
    let sixteenths = add(&mut s, 10.0, json!({"tolerance": tight}));
    assert_eq!(read(&mut s, sixteenths), (Some("3 15/16 ±0.001".into()), false), "3.9375 is within 0.001 of 3.937");
    let halves =
        add(&mut s, 20.0, json!({"fraction_denominator": 2, "length_format": "fractional_inch", "tolerance": {"plus": 0.01, "minus": 0.01}}));
    assert_eq!(read(&mut s, halves), (Some("4 ±0.01".into()), true), "4 is 0.063 from 3.937");
    let decimal = add(&mut s, 30.0, json!({"length_format": "decimal", "decimals": 2, "tolerance": tight}));
    assert_eq!(read(&mut s, decimal), (Some("3.94 ±0.001".into()), true), "the decimal check as before");
    // The drawing's own fractions are checked the same way.
    run(&mut s, "drawing.set", json!({"fraction_denominator": 2}));
    assert!(read(&mut s, sixteenths).1, "at halves the drawing's dimension reads 4");
}

/// A drawing's second unit is part of what its dimensions are drawn in (#22084): setting one draws
/// the sheet's dimensions again with the second value under the first, as a fresh sheet draws them,
/// and taking it away draws them as they were.
#[test]
fn changing_the_second_unit_draws_the_dimensions_again() {
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}}));
    let one = settled(&mut s, sheet);
    run(&mut s, "drawing.set", json!({"alternate_unit": {"unit": "in", "decimals": 2, "place": "below"}}));
    let two = settled(&mut s, sheet);
    assert_ne!(bytes(&two.scene), bytes(&one.scene), "the sheet was drawn again");
    assert_eq!(bytes(&two.scene), bytes(&built(&s, sheet).scene), "as a fresh sheet draws it");
    run(&mut s, "drawing.set", json!({"alternate_unit": null}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&one.scene), "and back");
}

/// Showing the units (#34893) draws the sheet's dimensions again, as a fresh sheet draws them, and
/// hiding them draws them as they were.
#[test]
fn showing_the_units_draws_the_dimensions_again() {
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}}));
    let alone = settled(&mut s, sheet);
    run(&mut s, "drawing.set", json!({"show_units": true}));
    let shown = settled(&mut s, sheet);
    assert_ne!(bytes(&shown.scene), bytes(&alone.scene), "the sheet was drawn again");
    assert_eq!(bytes(&shown.scene), bytes(&built(&s, sheet).scene), "as a fresh sheet draws it");
    run(&mut s, "drawing.set", json!({"show_units": false}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&alone.scene), "and back");
}

/// A view drawn again takes its dimensions with it, through the view's job: that read asks for a
/// font too, as the window's other reads do, so a step never waits for the search. The character is
/// this test's alone.
#[test]
fn a_view_drawn_again_reads_its_dimensions_text_without_waiting() {
    let (mut s, sheet, [front, _]) = front_and_top();
    settled(&mut s, sheet);
    let p = json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}});
    let added = run(&mut s, "drawing.dimension.add", p)["dimension"].as_str().and_then(ids::decode).unwrap();
    // Its text through edit, which lays nothing out: add asks for a font itself (it never waits), and
    // the read this test watches must be the first to ask.
    run(&mut s, "drawing.dimension.edit", json!({"dimension": ids::encode(added), "set": {"override_text": "\u{30f8} 100"}}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:4"}}));
    extract(&mut s, sheet).unwrap();
    // Both views wait (the top one is projected from the front one): step until the front view's
    // job has read its dimension.
    let mut waiting = true;
    while !s.drawing_scenes.dimensions.contains_key(&added) {
        assert!(waiting, "every view is drawn and the dimension wasn't read");
        waiting = step(&mut s);
    }
    assert!(s.drawing_scenes.dimensions[&added].drawn.pending, "the view's job asked, not waited");
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
    assert!(!s.drawing_scenes.dimensions[&added].drawn.pending);
}

/// Adding a dimension whose number needs a font to fall back to never waits for the search, as add
/// and its dry run run on the window thread: the reply has no layout and says its text waits. Once the
/// sheet has drawn it, inspect has the layout. The character is this test's alone.
#[test]
fn adding_a_dimension_never_waits_for_its_texts_font() {
    let (mut s, sheet, [front, _]) = front_and_top();
    settled(&mut s, sheet);
    let p = json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}, "override_text": "\u{30f9} 100"});
    let added = run(&mut s, "drawing.dimension.add", p);
    let waits = "its text waits for a font to fall back to; drawing.scene draws it when one is found";
    assert!(added.get("layout").is_none() && added["layout_why"] == json!(waits), "{added}");
    settled(&mut s, sheet);
    // Found, or known to be in no font: either way the answer is in, and the layout with it.
    let inspected = run(&mut s, "drawing.dimension.inspect", json!({"dimension": added["dimension"]}));
    assert!(inspected.get("layout").is_some() && inspected["layout_why"] != json!(waits), "{inspected}");
}

/// The model's state alone changing, the design and the sheet as they were, sets the title
/// block's text again: its mass is read from the state, not the design.
#[test]
fn a_title_blocks_text_follows_the_model_state_alone() {
    use solidcraft_geom::cell::{Content, Format, Part, Source};
    use solidcraft_geom::title_block::CellKind;
    let (mut s, sheet, _) = front_and_top();
    let drawing = ids::encode(s.open_drawing.unwrap());
    let source = s.drawing("test").unwrap().sources[0].id;
    let mut block = solidcraft_geom::title_block::default_block();
    let mass = block.cells.iter_mut().find_map(|c| if let CellKind::Text(text) = &mut c.kind { Some(text) } else { None }).unwrap();
    mass.content = Content(vec![Part::Field { source: Source::Component, key: "mass".into(), format: Format::default() }]);
    let documents = json!({"source": ids::encode(source), "component": 0});
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block, "documents": documents}));
    let without_tower = s.model.clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new_body"}));
    let bodies: Vec<String> = s.model.state().bodies.iter().map(|body| body.name.clone()).collect();
    run(&mut s, "material.assign", json!({"bodies": bodies, "material": "Steel"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    settled(&mut s, sheet);
    let shown = |s: &Session| s.drawing_scenes.last.as_ref().unwrap().cells.clone();
    let with_tower = shown(&s);

    // The state from before the tower, the design unchanged.
    s.model = without_tower;
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
    assert_ne!(shown(&s), with_tower, "the mass read from the model's state as it is");
}

/// Closing the drawing drops its scenes and the world states they hold, and keeps each view's lines,
/// and each dimension's, with no world state. Opened again with nothing changed, its views show those
/// lines, up to date, and none is drawn: only its dimensions are read again.
#[test]
fn closing_the_drawing_keeps_its_lines_for_when_it_opens_again() {
    let (mut s, sheet, [front, _]) = front_and_top();
    top_edge(&mut s, front);
    let id = s.open_drawing.unwrap();
    let drawing = ids::encode(id);
    let before = settled(&mut s, sheet);
    let state = s.world_state().unwrap();
    run(&mut s, "drawing.close", json!({}));
    let cache = &s.drawing_scenes;
    assert!(cache.views.is_empty() && cache.dimensions.is_empty() && cache.last.is_none() && cache.shown.is_none() && cache.drawing.is_none());
    let kept = cache.kept.of(id).expect("kept at the close");
    assert_eq!((kept.views.len(), kept.dimensions.len()), (2, 1));
    let mut states = kept.views.values().map(|e| &e.state).chain(kept.dimensions.values().map(|e| &e.state));
    assert!(states.all(|held| !Arc::ptr_eq(held, &state) && held.bodies.is_empty()), "a closed drawing holds no model");
    assert!(!step(&mut s));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let reopened = extract(&mut s, sheet).unwrap();
    // A new scene, so a new number: the page can't take it for the one it showed before.
    assert!(reopened.stale.is_empty() && reopened.generation > before.generation, "{:?}", reopened.stale);
    assert_eq!(reopened.stale_dimensions.len(), 1);
    let after = settled(&mut s, sheet);
    assert_eq!((bytes(&after.scene), s.drawing_scenes.projections), (bytes(&before.scene), 0));
}

/// The lines kept at a close come back numbered from the reopened cache's serial, which starts over:
/// so a view drawn again after the reopen never gets back the number it has in the scene assembled
/// then, and the sheet shows its new lines, not that scene again. The front view is drawn as many
/// times after the reopen as before the close, which would give it its old number back.
#[test]
fn a_view_drawn_again_after_a_reopen_shows_its_new_lines() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    let scale = |s: &mut Session, to: &str| run(s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": to}}));
    settled(&mut s, sheet);
    for to in ["1:3", "1:4", "1:5"] {
        scale(&mut s, to);
        settled(&mut s, sheet);
    }
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "drawing.open", drawing);
    let reopened = extract(&mut s, sheet).unwrap();
    let assembled = s.drawing_scenes.views[&front].serial;
    // Drawn again, with no read of the sheet between, until its number reaches the one assembled.
    for to in ["1:6", "1:8", "1:10", "1:20", "1:25", "1:50"] {
        scale(&mut s, to);
        while step(&mut s) {}
        if s.drawing_scenes.views[&front].serial >= assembled {
            break;
        }
    }
    let now = extract(&mut s, sheet).unwrap();
    assert!(now.generation > reopened.generation, "a new scene, not the one assembled at the reopen");
    assert_eq!(bytes(&now.scene), bytes(&built(&s, sheet).scene));
}

/// Opened again with nothing changed, before any sheet is drawn, `drawing.status` says its views are
/// current: the lines kept for them show what the model shows, so none waits to be drawn.
#[test]
fn opened_again_its_status_says_the_kept_lines_are_current() {
    let (mut s, sheet, _) = front_and_top();
    let drawing = ids::encode(s.open_drawing.unwrap());
    settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "current") && reply["waiting"] == json!(0), "{reply}");
    assert!(extract(&mut s, sheet).unwrap().stale.is_empty());
    assert_eq!(s.drawing_scenes.projections, 0);
}

/// A change that leaves every body where it was and as it was draws no view: a sketch (a new feature,
/// so a new world state, that adds no body), and a model edit taken back before its views were drawn
/// again.
#[test]
fn a_change_that_shows_the_same_draws_no_view() {
    let (mut s, sheet, _) = front_and_top();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    let before = settled(&mut s, sheet);
    let state = s.world_state().unwrap();
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Note"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "drawing.open", drawing.clone());
    assert!(!Arc::ptr_eq(&state, &s.world_state().unwrap()), "a new world state");
    assert!(extract(&mut s, sheet).unwrap().stale.is_empty());

    run(&mut s, "drawing.close", json!({}));
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    run(&mut s, "drawing.open", drawing);
    assert_eq!(extract(&mut s, sheet).unwrap().stale.len(), 2, "40 tall shows otherwise");
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    // A step or a job straight after the change, with no extract between, finds nothing to draw either.
    assert!(begin(&mut s).is_none());
    assert!(!step(&mut s));
    let back = extract(&mut s, sheet).unwrap();
    assert!(back.stale.is_empty(), "{:?}", back.stale);
    assert_eq!((bytes(&back.scene), s.drawing_scenes.projections), (bytes(&before.scene), 0));
}

/// A body renamed while the drawing was closed draws its views again, so a press on a line names it
/// as it is called now.
#[test]
fn a_renamed_body_draws_again() {
    let (mut s, sheet, _) = front_and_top();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Brick"}));
    run(&mut s, "drawing.open", drawing);
    assert_eq!(extract(&mut s, sheet).unwrap().stale.len(), 2);
    settled(&mut s, sheet);
    assert_eq!(line_under(&mut s, sheet, [150.0, 155.2], 0.5)["body"], json!("Brick"));
}

/// A part made a reference while the drawing was closed stands where it stood, but draws as a
/// reference part now: its views draw again.
#[test]
fn a_part_made_reference_draws_again() {
    let (design, over) = under_and_over();
    let (mut s, sheet, _) = front_and_top_of(design);
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "occurrence.bom_type", json!({"occurrence": over, "bom_type": "reference"}));
    run(&mut s, "drawing.open", drawing);
    assert_eq!(extract(&mut s, sheet).unwrap().stale.len(), 2);
}

/// [`two_cubes`] with an exploded view, Apart, moving the second 30 mm further along x, and a drawing
/// of them, open, with no title block: two assembled front views and one drawing Apart, each at 1:1.
/// The session, the sheet, the two assembled views, the exploded one and Apart's id.
fn two_assembled_one_apart() -> (Session, u64, [u64; 3], u64) {
    let (mut s, [_, second]) = two_cubes();
    let apart =
        run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": second, "translate": [30, 0, 0]}]}))["view"].as_u64().unwrap();
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(&mut d.sheets[0]).set_title_block(None);
    let mut id_source = solidcraft_doc::ids::IdSource::seeded(13048);
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    let mut add = |d: &mut Drawing, at: [f64; 2], exploded: Option<Exploded>| {
        let id = d.allocate_id(&mut id_source).unwrap();
        let settings = ViewOverrides { scale: Some("1:1".parse().unwrap()), exploded, ..ViewOverrides::default() };
        let kind = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) };
        d.add_views([Arc::new(View {
            id,
            sheet,
            kind,
            place: ViewPlace::At(at),
            settings,
            reference_shown_percent: 0.0,
            centre_marks: None,
            label: None,
            rotation: 0.0,
            breaks: None,
            name: String::new(),
        })]);
        id
    };
    let views = [
        add(&mut d, [60.0, 150.0], None),
        add(&mut d, [60.0, 250.0], Some(Exploded::Assembled)),
        add(&mut d, [250.0, 150.0], Some(Exploded::View(apart))),
    ];
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, sheet, views, apart)
}

/// Centre references read the assembled model. Refuse new ones on exploded views and hold
/// existing records rather than placing them against the wrong part positions.
#[test]
fn centre_annotations_on_exploded_views_are_refused_or_held() {
    let mut s = Session::default();
    let first = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block", "operation": "new"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 52, "base": [50, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"]}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [150, 0, 0]}))["occurrence"].as_u64().unwrap();
    let apart =
        run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": second, "translate": [30, 0, 0]}]}))["view"].as_u64().unwrap();
    let (mut s, sheet, [front, top]) = front_and_top_of(s);
    let edge = json!({"point": [56, 0, 10], "path": [first]});
    let a = json!({"point": [0, 0, 0], "path": [first]});
    let b = json!({"point": [100, 0, 0], "path": [first]});
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"exploded": apart}}));
    let mark_params = |view| json!({"view": ids::encode(view), "edge": edge, "overshoot_mm": 2.0});
    let line_params = |view| json!({"view": ids::encode(view), "a": a, "b": b, "overshoot_mm": 2.0});
    for (cmd, params) in [("drawing.center_mark.add", mark_params(top)), ("drawing.center_line.add", line_params(top))] {
        let error = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(error.contains("on an exploded view"), "{error}");
    }

    let mark = run(&mut s, "drawing.center_mark.add", mark_params(front))["mark"].clone();
    let line = run(&mut s, "drawing.center_line.add", line_params(front))["line"].clone();
    let edit = json!({"view": ids::encode(front), "set": {"exploded": apart}});
    let error = s.execute("drawing.view.edit", &edit).unwrap_err().to_string();
    assert!(error.contains("exploded view with centre annotations"), "{error}");
    let before = settled(&mut s, sheet);
    let mark_id = ids::decode(mark.as_str().unwrap()).unwrap();
    let line_id = ids::decode(line.as_str().unwrap()).unwrap();
    assert!(before.scene.groups.iter().any(|group| group.object == mark_id));
    assert!(before.scene.groups.iter().any(|group| group.object == line_id));

    // A saved file can still contain this combination, so the scene must be safe to read.
    let mut d = (**s.drawing("test").unwrap()).clone();
    let view = d.views.iter_mut().find(|view| view.id == front).unwrap();
    Arc::make_mut(view).settings.exploded = Some(Exploded::View(apart));
    s.doc_mut().put_drawing(Arc::new(d));
    let pending = extract(&mut s, sheet).unwrap();
    assert!(pending.stale.contains(&front));
    assert!(pending.scene.groups.iter().any(|group| group.object == mark_id));
    assert!(pending.scene.groups.iter().any(|group| group.object == line_id));
    let shown = settled(&mut s, sheet);
    let once = built(&s, sheet);
    assert_eq!(bytes(&shown.scene), bytes(&once.scene));
    assert_eq!(shown.annotation_failures, once.annotation_failures);
    for id in [mark_id, line_id] {
        assert!(!shown.scene.groups.iter().any(|group| group.object == id));
        assert!(shown.annotation_failures.iter().any(|failure| failure.object == id && failure.reason.contains("exploded view")));
    }
    for (cmd, params) in [("drawing.center_mark.inspect", json!({"mark": mark})), ("drawing.center_line.inspect", json!({"line": line}))] {
        let reply = run(&mut s, cmd, params);
        assert!(reply["warnings"].as_array().unwrap().iter().any(|warning| warning.as_str().unwrap().contains("exploded view")), "{reply}");
    }
    // An exploded saved view that has no visible bodies has no frame either. Both one-shot and
    // provider scenes still explain the omitted records, and Check names each record correctly.
    let mut d = (**s.drawing("test").unwrap()).clone();
    let view = d.views.iter_mut().find(|view| view.id == front).unwrap();
    Arc::make_mut(view).settings.hide = Some(vec![vec![first], vec![second]].into());
    s.doc_mut().put_drawing(Arc::new(d));
    let placeholder = settled(&mut s, sheet);
    assert!(matches!(placeholder.views.iter().find(|v| v.view == front).unwrap().status, Status::Placeholder(_)));
    assert_eq!(placeholder.annotation_failures, built(&s, sheet).annotation_failures);
    for id in [mark_id, line_id] {
        assert!(placeholder.annotation_failures.iter().any(|failure| failure.object == id && failure.reason.contains("exploded view")));
    }
    let check = run(&mut s, "drawing.check", json!({"sheet": ids::encode(sheet)}));
    for (id, kind) in [(mark_id, "centre_mark"), (line_id, "centre_line")] {
        assert!(
            check["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|finding| finding["kind"] == "failed" && finding["object"]["kind"] == kind && finding["object"]["id"] == ids::encode(id)),
            "{check}"
        );
    }
}

/// An exploded view is up to date by what it draws, not by what the design places: moving its parts
/// further apart draws it again and leaves the assembled views as they were; moving them back to
/// where they were drawn draws nothing.
#[test]
fn an_exploded_views_moves_draw_it_again_and_only_it() {
    let (mut s, sheet, [_, _, exploded], _) = two_assembled_one_apart();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    settled(&mut s, sheet);
    let moves = |s: &mut Session, x: f64| {
        run(s, "drawing.close", json!({}));
        let doc = s.doc_mut();
        let view = doc.assembly.exploded.first_mut().unwrap();
        view.moves[0].1 = cad_values::Vec3::new(x, 0.0, 0.0);
    };
    moves(&mut s, 60.0);
    run(&mut s, "drawing.open", drawing.clone());
    assert_eq!(extract(&mut s, sheet).unwrap().stale, vec![exploded]);
    settled(&mut s, sheet);
    moves(&mut s, 60.0);
    run(&mut s, "drawing.open", drawing);
    assert!(extract(&mut s, sheet).unwrap().stale.is_empty(), "the same moves draw the same");
}

/// A sheet read makes one copy of the session for each exploded view its views draw, shared by every
/// view that draws it, and none for the views that draw the design as it is placed.
#[test]
fn a_sheet_makes_one_copy_for_each_exploded_view_it_draws() {
    let (mut s, sheet, [assembled, own_assembled, exploded], _) = two_assembled_one_apart();
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(13049)).unwrap();
    let mut second = (*d.views.iter().find(|v| v.id == exploded).unwrap().as_ref()).clone();
    (second.id, second.place) = (id, ViewPlace::At([250.0, 250.0]));
    d.add_views([Arc::new(second)]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d.clone()));
    let mut sessions = crate::drawing_view::ViewSessions::new(&s);
    for view in [assembled, own_assembled, exploded, id] {
        let resolved = d.resolve_view(view).unwrap();
        sessions.of(&resolved).unwrap();
    }
    assert_eq!(sessions.copies(), 1);
    built(&s, sheet);
}

/// A sheet read makes one copy of the session for each state of the assembly its views draw: two views
/// of the hinge turned up share one, a third turned up and exploded has its own, and the view of the
/// design's placement needs none.
#[test]
fn a_sheet_makes_one_copy_for_each_choice_it_draws() {
    let (mut s, designed, _) = hinge_pair();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    add_a_pin(&mut s);
    let leaf = s.doc.occurrences.iter().find(|o| o.name.starts_with("Leaf")).map(|o| o.id).unwrap();
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": leaf, "translate": [0, 30, 0]}]}));
    run(&mut s, "drawing.open", drawing);
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let view = |s: &mut Session, at: [f64; 2], exploded: &str| {
        let p = json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": at, "exploded": exploded,
                       "pose": [{"joint": "Hinge", "values": [90]}]});
        ids::decode(run(s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap()
    };
    let posed = [view(&mut s, [60.0, 250.0], "assembled"), view(&mut s, [150.0, 250.0], "assembled"), view(&mut s, [250.0, 250.0], "Apart")];
    let d = s.drawing("test").unwrap().clone();
    let mut sessions = crate::drawing_view::ViewSessions::new(&s);
    for view in [designed].into_iter().chain(posed) {
        sessions.of(&d.resolve_view(view).unwrap()).unwrap();
    }
    assert_eq!(sessions.copies(), 2);
    built(&s, sheet);
}

/// An exploded view's copy holds its moves in its own design (#13048), so every reader of where the
/// parts are sees them. Its bodies are placed as `explode.show`'s pending moves place them, body for
/// body, nothing is left pending, and the design keeps its placements.
#[test]
fn an_exploded_copy_holds_its_moves_in_its_own_design() {
    use crate::cmd::motion::{explode_moves, exploded_at};
    let (s, _, [.., apart], _) = two_assembled_one_apart();
    let placed = s.doc.occurrences.clone();
    let view = s.drawing("test").unwrap().resolve_view(apart).unwrap();
    let copy = crate::drawing_view::copy_for(&s, &Choice::of(&view)).unwrap().session;
    let mut shown = s.scratch();
    shown.pending_moves = exploded_at(&explode_moves(&shown, &s.doc.assembly.exploded[0]), 1.0);
    let boxes = |s: &Session| -> Vec<(String, String)> {
        s.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), format!("{:?}", b.body.exact_bounds().unwrap()))).collect()
    };
    assert_eq!(boxes(&copy), boxes(&shown));
    assert_ne!(copy.doc.occurrences, placed, "the moves are in the copy's design");
    assert!(copy.pending_moves.is_empty());
    assert_eq!(s.doc.occurrences, placed);
}

/// Two views at one step of a motion study share one copy, and a view at another step has its own.
#[test]
fn views_at_one_study_step_share_one_copy() {
    let (mut s, designed, _) = hinge_pair();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "motion.study", json!({"name": "Open", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 90]]}]}));
    run(&mut s, "drawing.open", drawing);
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let view = |s: &mut Session, at: [f64; 2], step: u32| {
        let p = json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": at, "pose": {"study": "Open", "step": step}});
        ids::decode(run(s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap()
    };
    let at_steps = [view(&mut s, [60.0, 250.0], 4), view(&mut s, [150.0, 250.0], 4), view(&mut s, [250.0, 250.0], 7)];
    let d = s.drawing("test").unwrap().clone();
    let mut sessions = crate::drawing_view::ViewSessions::new(&s);
    for view in [designed].into_iter().chain(at_steps) {
        sessions.of(&d.resolve_view(view).unwrap()).unwrap();
    }
    assert_eq!(sessions.copies(), 2);
    built(&s, sheet);
}

/// View `id`'s strokes in `scene`: each path, its width and its dashes' lengths.
fn strokes_of(scene: &Scene, id: u64) -> Vec<(Vec<Seg2>, f64, Option<Vec<f64>>)> {
    let items = scene.groups.iter().filter(|g| g.object == id && g.kind == ObjectKind::View).flat_map(|g| &g.items);
    let stroke = |item: &Item| match item {
        Item::Stroke { path, width_mm, pattern, .. } => Some((path.clone(), *width_mm, pattern.as_ref().map(|p| p.lengths_mm.clone()))),
        _ => None,
    };
    items.filter_map(stroke).collect()
}

/// The box round `strokes`' paths.
fn stroke_box(strokes: &[(Vec<Seg2>, f64, Option<Vec<f64>>)]) -> Aabb2 {
    strokes.iter().flat_map(|(path, ..)| path).fold(Aabb2::EMPTY, |b, seg| b.union(&seg.bounds()))
}

/// [`hinge_pair`]'s view with an overlay of the leaf turned up (#13048): the session, the sheet and
/// the view.
fn overlaid_hinge() -> (Session, u64, u64) {
    let (mut s, view, _) = hinge_pair();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"overlays": [[{"joint": "Hinge", "values": [90]}]]}}));
    (s, sheet, view)
}

/// An overlay of the hinge with its leaf turned up (#13048): the view draws its own lines as they were,
/// then the leaf a second time, turned up, in narrow long-dashed double-dotted lines (ISO 128-20
/// type 05). The plate, which the overlay doesn't move, is drawn once. Built at once and drawn by the
/// provider, the sheet is the same bytes.
#[test]
fn an_overlay_draws_the_parts_its_position_moves_in_phantom_lines() {
    let (mut s, view, _) = hinge_pair();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let before = strokes_of(&built(&s, sheet).scene, view);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"overlays": [[{"joint": "Hinge", "values": [90]}]]}}));
    let (own, phantom): (Vec<_>, Vec<_>) = strokes_of(&built(&s, sheet).scene, view).into_iter().partition(|(.., dashes)| dashes.is_none());
    assert_eq!(own, before, "the view's own lines are as they were");
    let group = LineGroup::DEFAULT;
    assert!(!phantom.is_empty());
    // ISO 128-20 Table 3: a long dash of 24 narrow-line widths, then two dots of half a width, each
    // after a gap of 3, and a gap of 3 to end.
    let d = LineKind::Thin.width_mm(group);
    let type_05 = vec![24.0 * d, 3.0 * d, 0.5 * d, 3.0 * d, 0.5 * d, 3.0 * d];
    for (_, width, dashes) in &phantom {
        assert_eq!((*width, dashes.clone()), (LineKind::Thin.width_mm(group), Some(type_05.clone())));
    }
    // The leaf turned up, seen from above: 40 mm along its hinge, 2 mm across, inside the plate's
    // and leaf's 40 x 40; the plate's own 40 x 20 isn't drawn again.
    let (leaf, all) = (stroke_box(&phantom), stroke_box(&own));
    assert!((leaf.size().x - 40.0).abs() < 1e-6 && (leaf.size().y - 2.0).abs() < 1e-6, "{leaf:?}");
    assert!(all.inflated(1e-6).contains(leaf.min) && all.inflated(1e-6).contains(leaf.max), "{leaf:?} {all:?}");
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
}

/// A view read alone, as a dimension laid out on its own reads it ([`super::view_shape_now`]), holds
/// its overlays as on its sheet (#13048): the hinge posed with its leaf up, with an overlay of the
/// design's placement (the leaf flat beyond it), is taller than the posed hinge alone.
#[test]
fn a_view_read_alone_holds_its_overlays() {
    let (mut s, view, _) = hinge_pair();
    let height = |s: &mut Session, set: Value| {
        run(s, "drawing.view.edit", json!({"view": ids::encode(view), "set": set}));
        let d = s.drawing("test").unwrap().clone();
        super::view_shape_now(s, &d, view).and_then(|shape| shape.boundary).map(|b| b.size().y)
    };
    let posed = height(&mut s, json!({"pose": [{"joint": "Hinge", "values": [90]}]})).unwrap();
    let overlaid = height(&mut s, json!({"overlays": ["designed"]})).unwrap();
    assert!(overlaid > posed * 1.5, "{overlaid} {posed}");
}

/// The provider draws an overlaid view again when only its overlay moves: a limit on the hinge, set
/// while the drawing is closed, holds the overlay's leaf at 60°, and the view's kept lines aren't
/// taken for it, though the view's own parts are where they were.
#[test]
fn an_overlay_that_moves_alone_draws_its_view_again() {
    let (mut s, sheet, view) = overlaid_hinge();
    let height = |s: &mut Session| {
        let strokes = strokes_of(&settled(s, sheet).scene, view);
        stroke_box(&strokes.into_iter().filter(|(.., dashes)| dashes.is_some()).collect::<Vec<_>>()).size().y
    };
    assert!((height(&mut s) - 2.0).abs() < 1e-6);
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": 0, "max": 60}));
    run(&mut s, "drawing.open", drawing);
    // At 60°: 20 cos 60° across the plate, and 2 sin 60° of its thickness.
    let at_60 = 20.0 * 60f64.to_radians().det_cos() + 2.0 * 60f64.to_radians().det_sin();
    assert!((height(&mut s) - at_60).abs() < 1e-6, "{}", height(&mut s));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
}

/// An overlay naming a joint the design no longer has draws without it, here the design's own
/// placement, so it moves nothing and draws nothing; the sheet's entry for the view says so.
#[test]
fn an_overlay_naming_a_gone_joint_says_so() {
    let (mut s, sheet, view) = overlaid_hinge();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    run(&mut s, "drawing.open", drawing);
    let built = built(&s, sheet);
    assert!(strokes_of(&built.scene, view).iter().all(|(.., dashes)| dashes.is_none()));
    let state = built.views.iter().find(|v| v.view == view).unwrap();
    assert_eq!(state.why.as_deref(), Some("its overlay 1 names 1 joint the design no longer has"));
}

/// Views share the copy an overlay draws from: the overlay's key is its view's own choice in the
/// overlay's position, so a second view with the same overlay, and a view drawn in that position,
/// make no copy of their own.
#[test]
fn overlays_share_their_copies() {
    let (mut s, sheet, first) = overlaid_hinge();
    let p = json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [60, 250], "overlays": [[{"joint": "Hinge", "values": [90]}]]});
    let second = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    let p =
        json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [250, 250], "pose": [{"joint": "Hinge", "values": [90]}]});
    let posed = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    let mut sessions = crate::drawing_view::ViewSessions::new(&s);
    for view in [first, second] {
        let view = crate::drawing_view::drawn_view(&s, &d, view).unwrap();
        let own = crate::drawing_view::shown_by(&mut sessions, &view).unwrap();
        let drawn = crate::drawing_view::overlays(&mut sessions, &view, &own);
        assert!(drawn.iter().all(|(_, set)| set.as_ref().is_ok_and(|set| set.bodies.len() == 1)), "the leaf alone moves");
    }
    sessions.of(&d.resolve_view(posed).unwrap()).unwrap();
    assert_eq!(sessions.copies(), 1);
}

/// A detail view of an overlaid view draws the overlay too, cut to its window like its own lines: a
/// circle of 5 mm round the hinge's corner, (40, 20) on the top view's plane, at twice the view's 1:1.
/// Uncut, the turned-up leaf's phantom lines would run 80 mm across the sheet.
#[test]
fn a_detail_of_an_overlaid_view_cuts_the_overlay_to_its_window() {
    let (mut s, sheet, view) = overlaid_hinge();
    let p = json!({"parent": ids::encode(view), "boundary": {"circle": {"centre": [40.0, 20.0], "radius": 5.0}}, "place": {"at": [300.0, 100.0]}});
    let made = run(&mut s, "drawing.view.detail", p);
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    assert_eq!(made["scale"]["text"].as_str(), Some("2:1"), "{made}");
    let built = built(&s, sheet);
    assert_eq!(built.views.iter().find(|v| v.view == detail).map(|v| v.status.clone()), Some(Status::Drawn));
    let phantom: Vec<_> = strokes_of(&built.scene, detail).into_iter().filter(|(.., dashes)| dashes.is_some()).collect();
    assert!(!phantom.is_empty(), "the overlay's leaf crosses the region");
    let centre = Vec2::new(300.0, 100.0);
    let points = phantom.iter().flat_map(|(path, ..)| path.iter().flat_map(|seg| [seg.start(), seg.end()]));
    assert!(points.into_iter().all(|p| (p - centre).len() <= 10.0 + 1e-6), "inside the window: {phantom:?}");
}

/// How wide view `id` is on sheet `sheet` built at once, round what it draws, in paper millimetres.
fn drawn_width(s: &Session, sheet: u64, id: u64) -> f64 {
    built(s, sheet).objects.iter().find(|o| o.object == id).map_or(f64::NAN, |o| o.bounds_mm.size().x)
}

/// Views of one row of the configuration table share one copy, and a view of the design's active row,
/// which the design matches, draws the design itself, with no copy (#13048). Once `L` is edited by
/// hand the design no longer matches its active row, so a view of that row draws the row, from a copy
/// of its own.
#[test]
fn views_of_one_row_share_one_copy_and_the_active_row_needs_none() {
    let (mut s, sheet, [front, top], _) = configured_front_and_top();
    let default = s.doc.configs.active_row().map(|row| row.id).unwrap();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
    let p = json!({"sheet": ids::encode(sheet), "view": "front", "scale": "1:2", "position_mm": [300, 80], "configuration": default});
    let own_row = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    let copies = |s: &Session| {
        let d = s.drawing("test").unwrap().clone();
        let mut sessions = crate::drawing_view::ViewSessions::new(s);
        for view in [front, top, own_row] {
            sessions.of(&d.resolve_view(view).unwrap()).unwrap();
        }
        sessions.copies()
    };
    assert_eq!(copies(&s), 1);
    let widths = |s: &Session| [front, top, own_row].map(|view| drawn_width(s, sheet, view));
    assert!(widths(&s).iter().zip([60.0, 60.0, 50.0]).all(|(got, want)| (got - want).abs() < 1e-6), "{:?}", widths(&s));
    in_the_model(&mut s, "parameters.change", json!({"name": "L", "expression": "110 mm"}));
    assert_eq!(copies(&s), 2, "the design no longer matches Default");
    assert!((drawn_width(&s, sheet, own_row) - 50.0).abs() < 1e-6, "the row, not the design's 55: {:?}", widths(&s));
}

/// A preview's copy of the session, made at every step of the pointer, shares its page's lines rather than
/// copying them (#32755): a view of a large assembly has hundreds of thousands, and their memory with them.
#[test]
fn a_previews_copy_shares_the_lines_of_its_page() {
    let (mut s, sheet, [front, top], _) = configured_front_and_top();
    run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    let copy = s.scratch_for_preview();
    for view in [front, top] {
        let lines = |s: &Session| s.drawing_scenes.views.get(&view).and_then(|entry| entry.drawn.group.clone());
        let (page, kept) = (lines(&s).expect("the page drew the view"), lines(&copy).expect("the copy keeps the view"));
        assert!(Arc::ptr_eq(&page, &kept), "the copy has lines of its own");
    }
}

/// A view of a row the design no longer has is its placeholder, and so are the views that follow it:
/// each can still be picked, by the 20 x 20 mm round its centre (#13048).
#[test]
fn a_view_of_a_deleted_row_is_an_object_at_its_placeholder() {
    let (mut s, sheet, [front, top], _) = configured_front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
    in_the_model(&mut s, "config.row", json!({"name": "Long", "delete": true}));
    let scene = built(&s, sheet);
    for (view, min, max) in [(front, [140.0, 140.0], [160.0, 160.0]), (top, [140.0, 210.0], [160.0, 230.0])] {
        let status = scene.views.iter().find(|v| v.view == view).map(|v| v.status.clone());
        assert_eq!(status, Some(Status::Placeholder(Unmeasured::NoConfiguration)));
        let object = scene.objects.iter().find(|o| o.object == view).unwrap();
        assert!(near(&object.bounds_mm, min, max) && object.boundary_mm == Some(object.bounds_mm), "{object:?}");
    }
}

/// A view of a configuration of its own draws from a copy that evaluates the design, so only its job
/// makes that copy (#13048). Behind after `L` is edited by hand, though it would show the same, the
/// window's paths (the sheet extracted a hundred times, the drawing's standing, the job asked for)
/// copy nothing and leave it behind; its job draws it.
#[test]
fn only_its_job_makes_a_configuration_views_copy() {
    let (mut s, sheet, [front, top], _) = configured_front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
    settled(&mut s, sheet);
    in_the_model(&mut s, "parameters.change", json!({"name": "L", "expression": "110 mm"}));
    crate::tests::doc_copies::take();
    for _ in 0..100 {
        extract(&mut s, sheet).unwrap();
    }
    let d = s.drawing("test").unwrap().clone();
    standing(&mut s, &d);
    let job = begin(&mut s).unwrap();
    assert_eq!(crate::tests::doc_copies::take(), 0, "nothing copied on the window's thread");
    let mut behind = vec![front, top];
    behind.sort_unstable();
    assert_eq!(extract(&mut s, sheet).unwrap().stale, behind);
    assert!(finish(&mut s, job.run()));
    assert!(crate::tests::doc_copies::take() > 0, "the job made it");
    let answer = settled(&mut s, sheet);
    assert!(answer.stale.is_empty() && answer.views.iter().all(|v| v.status == Status::Drawn));
    assert_eq!(bytes(&answer.scene), bytes(&built(&s, sheet).scene));
}

/// A dimension on a view of a configuration of its own, edited while its view is up to date, isn't read
/// again on the window's paths, as its view's copy evaluates the design ([`Choice::evaluates`]): the
/// view is handed back to its job, which reads it with its lines, on the row: the top front edge
/// measures Long's 120 mm (#13048).
#[test]
fn a_configuration_views_dimension_is_read_again_by_its_job() {
    let (mut s, sheet, [front, _], _) = configured_front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
    let p = json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}});
    let added = run(&mut s, "drawing.dimension.add", p)["dimension"].clone();
    settled(&mut s, sheet);
    run(&mut s, "drawing.dimension.edit", json!({"dimension": added, "set": {"offset_mm": 15}}));
    crate::tests::doc_copies::take();
    extract(&mut s, sheet).unwrap();
    assert!(step(&mut s), "the view's job is still to run");
    assert_eq!(crate::tests::doc_copies::take(), 0, "nothing copied on the window's paths");
    assert!(extract(&mut s, sheet).unwrap().stale.contains(&front), "handed back to its job");
    let answer = settled(&mut s, sheet);
    assert!(answer.stale.is_empty());
    assert_eq!(bytes(&answer.scene), bytes(&built(&s, sheet).scene));
    let read = run(&mut s, "drawing.dimension.inspect", json!({"dimension": added}));
    assert!(read["value"].as_f64().is_some_and(|value| (value - 120.0).abs() < 1e-9), "{read}");
}

/// A dimension on a view of a configuration of its own whose text waits for its font is drawn again by
/// its view's job once the font is found, never on the window's paths, which would copy the design
/// (#13048). The character is this test's alone.
#[test]
fn a_configuration_views_waiting_text_is_drawn_by_its_job() {
    let (mut s, sheet, [front, _], _) = configured_front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
    let p = json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}});
    let added = run(&mut s, "drawing.dimension.add", p)["dimension"].clone();
    let id = added.as_str().and_then(ids::decode).unwrap();
    settled(&mut s, sheet);
    // Its text through edit, which lays nothing out, so the view's job is the first to ask for its font.
    run(&mut s, "drawing.dimension.edit", json!({"dimension": added, "set": {"override_text": "\u{30f6} 100"}}));
    extract(&mut s, sheet).unwrap();
    assert!(step(&mut s), "handed back to its job");
    step(&mut s);
    assert!(s.drawing_scenes.dimensions[&id].drawn.pending, "the view's job asked, not waited");
    crate::tests::doc_copies::take();
    let handed = extract(&mut s, sheet).unwrap();
    assert_eq!(crate::tests::doc_copies::take(), 0, "nothing copied on the window's paths");
    assert!(handed.stale.contains(&front), "handed back to its job again");
    // Its view, out of date now, no longer counts its text, which still waits: a page that stepped before it
    // extracted would otherwise stop with nothing out of date and nothing waiting.
    assert!(handed.waiting_for_fonts, "the answer still says its text is waiting");
    let answer = settled(&mut s, sheet);
    assert!(!s.drawing_scenes.dimensions[&id].drawn.pending, "its job set the text");
    assert_eq!(bytes(&answer.scene), bytes(&built(&s, sheet).scene));
    let read = run(&mut s, "drawing.dimension.inspect", json!({"dimension": added}));
    assert!(read["value"].as_f64().is_some_and(|value| (value - 120.0).abs() < 1e-9), "{read}");
}

/// A panic while a view's job makes its copy of another configuration fails the view, and the view
/// that follows it, saying why; each is then up to date, so the next tick asks for nothing and the
/// copy isn't made again every frame (#13048).
#[test]
fn a_copy_that_panics_in_its_job_fails_its_view_and_is_not_asked_for_again() {
    let (mut s, sheet, [front, top], _) = configured_front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
    let answer = copy_panics::with(|| settled(&mut s, sheet));
    for view in [front, top] {
        let status = answer.views.iter().find(|v| v.view == view).map(|v| v.status.clone());
        assert_eq!(status, Some(Status::Failed(COPY_PANICKED.into())), "{view}");
    }
    assert!(answer.stale.is_empty() && begin(&mut s).is_none() && !step(&mut s), "nothing is asked for again");
}

/// A view's copy that panics after evaluating its row leaves only whole results in the evaluation cache
/// the design shares with it: the design then activates that row (with the drawing closed, as a model
/// edit has it) and draws it as a session whose copy never panicked does, Long's 120 mm at 1:2 (#13048).
#[test]
fn a_copy_that_panics_after_evaluating_leaves_the_design_drawing_its_row_right() {
    let width_after = |panics: bool| {
        let (mut s, sheet, [front, top], _) = configured_front_and_top();
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
        if panics {
            copy_panics::with(|| settled(&mut s, sheet));
        } else {
            settled(&mut s, sheet);
        }
        let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "config.activate", json!({"row": "Long"}));
        run(&mut s, "drawing.open", drawing);
        [drawn_width(&s, sheet, front), drawn_width(&s, sheet, top)]
    };
    let (panicked, fresh) = (width_after(true), width_after(false));
    assert_eq!(panicked, fresh);
    assert!(panicked.iter().all(|w| (w - 60.0).abs() < 1e-6), "{panicked:?}");
}

/// A view of a row whose features fail to build says so beside it once its job has drawn it, in the
/// words the sheet built at once says (#13048).
#[test]
fn a_views_job_says_its_row_rebuilds_with_errors() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "5 mm"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.sphere", json!({"radius": "R"}));
    run(&mut s, "config.configure", json!({"params": ["R"]}));
    run(&mut s, "config.row", json!({"name": "Broken", "values": {"R": "-1 mm"}}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Broken"}}));
    let says = Some("its configuration `Broken` rebuilds with 1 failing feature".to_string());
    let answer = settled(&mut s, sheet);
    assert_eq!(answer.views.iter().find(|v| v.view == front).map(|v| v.why.clone()), Some(says.clone()));
    assert_eq!(built(&s, sheet).views.iter().find(|v| v.view == front).map(|v| v.why.clone()), Some(says));
}

/// A view of a row that fails to build, in a position whose joint is gone, says both, the row first,
/// joined as `config.activate` joins its errors (#13048).
#[test]
fn a_views_row_and_position_reasons_are_joined() {
    let (mut s, view, _) = hinge_pair();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    in_the_model(&mut s, "parameters.add", json!({"name": "R", "expression": "5 mm"}));
    in_the_model(&mut s, "solid.sphere", json!({"radius": "R"}));
    in_the_model(&mut s, "config.configure", json!({"params": ["R"]}));
    in_the_model(&mut s, "config.row", json!({"name": "Broken", "values": {"R": "-1 mm"}}));
    let set = json!({"configuration": "Broken", "pose": [{"joint": "Hinge", "values": [0]}]});
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": set}));
    in_the_model(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    let says = "its configuration `Broken` rebuilds with 1 failing feature; its position names 1 joint the design no longer has";
    assert_eq!(built(&s, sheet).views.iter().find(|v| v.view == view).and_then(|v| v.why.clone()).as_deref(), Some(says));
}

/// A view in a position of its own is up to date by what it draws: driving the hinge in the design
/// draws the view of the design's placement again and leaves the posed view as it was, and editing the
/// posed view's values draws it again and only it.
#[test]
fn a_driven_joint_redraws_a_designed_view_but_not_a_posed_one() {
    let (mut s, designed, _) = hinge_pair();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let pose = json!([{"joint": "Hinge", "values": [90]}]);
    let p = json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [150, 250], "pose": pose});
    let posed = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "values": [45]}));
    run(&mut s, "drawing.open", drawing);
    assert_eq!(extract(&mut s, sheet).unwrap().stale, vec![designed]);
    settled(&mut s, sheet);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(posed), "set": {"pose": [{"joint": "Hinge", "values": [30]}]}}));
    assert_eq!(extract(&mut s, sheet).unwrap().stale, vec![posed]);
}

/// A deleted joint that leaves a posed view's picture as it was keeps the view's lines, and says why on
/// the sheet: the view takes the new model without drawing again, and the reason with it.
#[test]
fn a_gone_joint_keeps_a_posed_views_lines_and_says_why() {
    let (mut s, view, _) = hinge_pair();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    // At the value the design has, so the leaf lies where it would without the joint.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"pose": [{"joint": "Hinge", "values": [0]}]}}));
    let why = |answer: &SheetView| answer.views.iter().find(|v| v.view == view).map(|v| v.why.clone());
    assert_eq!(why(&settled(&mut s, sheet)), Some(None));
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    run(&mut s, "drawing.open", drawing);
    let answer = extract(&mut s, sheet).unwrap();
    assert!(answer.stale.is_empty(), "the picture is the same, so nothing draws again: {:?}", answer.stale);
    assert_eq!(why(&answer), Some(Some("its position names 1 joint the design no longer has".into())));
}

/// How far apart the tips of `group`'s two arrowheads are on paper.
fn tips_apart(group: &Group) -> f64 {
    let tips = text_and_tips(group).1;
    assert_eq!(tips.len(), 2, "{tips:?}");
    tips[0].dist(tips[1])
}

/// From the first cube's left corner to the second's right one in [`two_cubes`], horizontal: 40
/// assembled.
fn across_the_cubes(s: &Session) -> Value {
    let (first, second) = (s.doc.occurrences[0].id, s.doc.occurrences[1].id);
    json!({"linear": {"a": {"point": [0, 0, 0], "path": [first]}, "b": {"point": [40, 0, 0], "path": [second]}, "direction": "horizontal"}})
}

/// A dimension on a view that draws an exploded view is read and drawn where the view draws its parts
/// (#13048), not held back: across the cubes, 40 apart assembled, it is drawn 40 + 30 = 70 apart at
/// 1:1 once the view is exploded, and nothing lists it out of date: not the scene, the export or
/// `drawing.status`. Drawing the view from another exploded view, the second cube 60 out, draws it
/// again, 100 apart, and so does a deferred drawing once updated.
#[test]
fn a_dimension_on_an_exploded_view_is_drawn_where_the_view_draws_its_parts() {
    let (mut s, sheet, [assembled, ..], apart) = two_assembled_one_apart();
    let kind = across_the_cubes(&s);
    let id = id_in(run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(assembled), "kind": kind})), "dimension");
    assert!((tips_apart(group_of(&built(&s, sheet).scene, id)) - 40.0).abs() < 1e-6);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(assembled), "set": {"exploded": apart}}));
    let shown = settled(&mut s, sheet);
    assert!((tips_apart(group_of(&shown.scene, id)) - 70.0).abs() < 1e-6);
    assert_eq!(bytes(&shown.scene), bytes(&built(&s, sheet).scene));
    let scene = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    assert!(scene.get("out_of_date").is_none(), "{scene}");
    let drawn: Vec<(Value, Value)> = scene["dimensions"].as_array().unwrap().iter().map(|d| (d["dimension"].clone(), d["drawn"].clone())).collect();
    assert_eq!(drawn, [(json!(ids::encode(id)), json!(true))], "{scene}");
    assert!(listed(&mut s, sheet).is_empty(), "nor does the export");
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "current") && out_of_date_dimensions(&reply).is_empty(), "{reply}");

    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    let second = s.doc.occurrences[1].id;
    run(&mut s, "explode.create", json!({"name": "Further", "moves": [{"occurrence": second, "translate": [60, 0, 0]}]}));
    run(&mut s, "drawing.open", drawing);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(assembled), "set": {"exploded": "Further"}}));
    assert!((tips_apart(group_of(&settled(&mut s, sheet).scene, id)) - 100.0).abs() < 1e-6);

    // Deferred and updated, it is read where the view draws its parts too.
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    assert!((tips_apart(group_of(&settled(&mut s, sheet).scene, id)) - 100.0).abs() < 1e-6, "deferred");
    let scene = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    assert!(scene.get("out_of_date").is_none(), "deferred: {scene}");
    assert!(out_of_date_dimensions(&status_of(&mut s).0).is_empty(), "deferred");
}

/// A note on the model of a view that draws an exploded view is read and drawn where the view draws
/// its parts, as a dimension is, whether its anchor or only a branch points at the model, and nothing
/// lists it out of date, deferred and updated too. Exploded, the view (at (60, 150), 1:1) is centred on the box's middle (35, 5),
/// so the second cube's bottom front edge's middle, (35 + 30, 0, 0), is at (60 + 30, 150 - 5).
#[test]
fn a_note_on_the_model_of_an_exploded_view_is_drawn_where_the_view_draws_its_parts() {
    let (mut s, sheet, [assembled, ..], apart) = two_assembled_one_apart();
    let second = s.doc.occurrences[1].id;
    let edge = json!({"point": [35, 0, 0], "path": [second]});
    let view = ids::encode(assembled);
    let note = |s: &mut Session, add: Value| id_in(run(s, "drawing.note.add", add), "note");
    let on_edge = note(&mut s, json!({"anchor": {"edge": {"view": view, "edge": edge}}, "at": [60, 40], "content": "Deburr"}));
    let branched = note(&mut s, json!({"anchor": {"view": view}, "at": [60, -40], "content": "Both", "branches": [{"edge": edge}]}));
    let plain = note(&mut s, json!({"anchor": {"view": view}, "at": [0, -40], "content": "Exploded"}));
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"exploded": apart}}));
    let shown = settled(&mut s, sheet);
    for id in [on_edge, branched] {
        let tips = text_and_tips(group_of(&shown.scene, id)).1;
        assert!(tips.len() == 1 && tips[0].dist(Vec2::new(90.0, 145.0)) < 1e-6, "{id}: {tips:?}");
    }
    let drawn: Vec<u64> = shown.scene.groups.iter().filter(|g| g.kind == ObjectKind::Note).map(|g| g.object).collect();
    assert_eq!(drawn, [on_edge, branched, plain], "from the top of the sheet down, a leader's tip counted");
    let scene = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    assert!(scene.get("out_of_date").is_none(), "{scene}");
    assert!(listed(&mut s, sheet).is_empty(), "nor does the export");

    // Deferred and updated, they are read where the view draws its parts too.
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let shown = settled(&mut s, sheet);
    for id in [on_edge, branched] {
        let tips = text_and_tips(group_of(&shown.scene, id)).1;
        assert!(tips.len() == 1 && tips[0].dist(Vec2::new(90.0, 145.0)) < 1e-6, "deferred {id}: {tips:?}");
    }
    let scene = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    assert!(scene.get("out_of_date").is_none(), "deferred: {scene}");
}

/// A dimension on a view in a position of its own is read and drawn where the view draws its parts
/// (#13048), not held back: on [`hinge_pair`]'s view posed at 90°, from the plate's far top corner
/// (0, 0, 2) to the leaf's free top corner, (0, 40, 2) as designed, turned about the hinge line (y 20,
/// z 0) to y 20 + 20 cos 90° - 2 sin 90° = 18: 18 apart at 1:1. Posed at 30° instead, it is drawn
/// again: 20 + 20 cos 30° - 2 sin 30° = 36.3205 apart.
#[test]
fn a_dimension_on_a_posed_view_is_drawn_and_follows_its_position() {
    let (mut s, view, _) = hinge_pair();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let leaf = s.doc.occurrences.iter().find(|o| o.name.starts_with("Leaf")).map(|o| o.id).unwrap();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"pose": [{"joint": "Hinge", "values": [90]}]}}));
    let kind = json!({"linear": {"a": [0, 0, 2], "b": {"point": [0, 40, 2], "path": [leaf]}, "direction": "vertical"}});
    let id = id_in(run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(view), "kind": kind})), "dimension");
    let before = settled(&mut s, sheet);
    assert!((tips_apart(group_of(&before.scene, id)) - 18.0).abs() < 1e-6);
    assert!(run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)})).get("out_of_date").is_none());
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"pose": [{"joint": "Hinge", "values": [30]}]}}));
    let after = settled(&mut s, sheet);
    let turned = 20.0 + 20.0 * 30f64.to_radians().det_cos() - 2.0 * 30f64.to_radians().det_sin();
    assert!((tips_apart(group_of(&after.scene, id)) - turned).abs() < 1e-6, "{turned}");
    assert_eq!(bytes(&after.scene), bytes(&built(&s, sheet).scene));
}

/// Each dimension on a sheet takes its own view's answer, whatever order its view's records come in
/// (#13048). [`hinge_pair`] with a pin and exploded view Apart moving the leaf 30 mm out along y, and
/// three top views at 1:1 whose ids put the exploded one first and the one of the design's placement
/// last, the other way round from the order their states sort in. One dimension on each, from the
/// plate's far top corner (0, 0, 2) to the leaf's free top corner (0, 40, 2): 40 + 30 = 70 exploded,
/// 20 - 2 = 18 posed at 90° (the corner turned up about the hinge line, y 20, z 0), 40 as designed.
#[test]
fn each_dimension_on_a_sheet_takes_its_own_views_answer() {
    use solidcraft_doc::drawing_view::{JointPose, Pose};
    let (mut s, _, hinge) = hinge_pair();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    add_a_pin(&mut s);
    let leaf = s.doc.occurrences.iter().find(|o| o.name.starts_with("Leaf")).map(|o| o.id).unwrap();
    let apart =
        run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": leaf, "translate": [0, 30, 0]}]}))["view"].as_u64().unwrap();
    run(&mut s, "drawing.open", drawing);
    let mut d = (**s.drawing("test").unwrap()).clone();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    let posed = Some(Pose::Joints(vec![JointPose { joint: hinge, values: vec![std::f64::consts::FRAC_PI_2] }].into()));
    // By id: exploded, posed, designed.
    let made = [(11, [80.0, 200.0], None, Some(Exploded::View(apart))), (12, [200.0, 200.0], posed, None), (13, [320.0, 200.0], None, None)];
    for (id, at, pose, exploded) in made {
        let settings = ViewOverrides { scale: Some("1:1".parse().unwrap()), pose, exploded, ..ViewOverrides::default() };
        let kind = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Top) };
        d.add_views([Arc::new(View {
            id,
            sheet,
            kind,
            place: ViewPlace::At(at),
            settings,
            reference_shown_percent: 0.0,
            centre_marks: None,
            label: None,
            rotation: 0.0,
            breaks: None,
            name: String::new(),
        })]);
    }
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    let kind = json!({"linear": {"a": [0, 0, 2], "b": {"point": [0, 40, 2], "path": [leaf]}, "direction": "vertical"}});
    let on = |s: &mut Session, view: u64| id_in(run(s, "drawing.dimension.add", json!({"view": ids::encode(view), "kind": kind})), "dimension");
    let want = [(on(&mut s, 11), 70.0), (on(&mut s, 12), 18.0), (on(&mut s, 13), 40.0)];
    let built = built(&s, sheet);
    for (id, apart) in want {
        assert!((tips_apart(group_of(&built.scene, id)) - apart).abs() < 1e-6, "{id}: {}", tips_apart(group_of(&built.scene, id)));
    }
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built.scene));
}

/// A deferred drawing draws nothing until `drawing.update`: then from the model as it is now, until
/// that changes. Reopened, it waits again. While it waits, every command that reads its sheet reads
/// what the page shows and lists what is out of date, and `drawing.status` says it is held.
#[test]
fn a_deferred_drawing_keeps_its_lines_until_it_is_updated() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    extract(&mut s, sheet).unwrap();
    assert!(!step(&mut s), "nothing is drawn before an update");
    assert!(begin(&mut s).is_none(), "nor asked for beside the window");
    assert_eq!(run(&mut s, "drawing.update", json!({}))["waiting"], 2);
    let before = settled(&mut s, sheet);
    assert!(before.stale.is_empty());

    run(&mut s, "drawing.close", json!({}));
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    run(&mut s, "drawing.open", drawing);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:4"}}));
    let held = settled(&mut s, sheet);
    assert_eq!((held.stale.len(), bytes(&held.scene)), (2, bytes(&before.scene)), "its last lines, out of date");
    let status = run(&mut s, "drawing.status", json!({}));
    assert_eq!((&status["held"], &status["waiting"]), (&json!(true), &json!(2)));
    let sheet_id = ids::encode(sheet);
    let scene = run(&mut s, "drawing.scene", json!({"sheet": sheet_id}));
    let mut listed: Vec<String> = serde_json::from_value(scene["out_of_date"].clone()).unwrap();
    listed.sort();
    let mut both = vec![ids::encode(front), ids::encode(top)];
    both.sort();
    assert_eq!(listed, both);
    assert_eq!(run(&mut s, "drawing.export", json!({"sheet": sheet_id}))["out_of_date"].as_array().map(Vec::len), Some(2));
    assert_eq!(s.drawing_scenes.projections, 0);

    run(&mut s, "drawing.update", json!({}));
    let now = settled(&mut s, sheet);
    assert_eq!((now.stale.len(), bytes(&now.scene)), (0, bytes(&built(&s, sheet).scene)));
    assert!(run(&mut s, "drawing.status", json!({})).get("held").is_none());
    assert!(run(&mut s, "drawing.scene", json!({"sheet": sheet_id})).get("out_of_date").is_none());

    // The next change waits again: back to 20 tall, its lines stay 40 tall.
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    let waiting = settled(&mut s, sheet);
    assert_eq!((waiting.stale.len(), bytes(&waiting.scene)), (2, bytes(&now.scene)));
}

/// The export scratch session shares the exact geometry of each drawn view and dimension with
/// the open session. A deep copy of the same geometry must not pass this pointer check (#4890).
#[test]
fn a_scratch_export_copy_shares_view_and_dimension_groups() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let dimension = front_edge(&mut s, front);
    settled(&mut s, sheet);
    let scratch = s.scratch_as_shown();
    let same_group = |a: &Arc<Group>, b: &Arc<Group>| Arc::ptr_eq(a, b);

    for view in [front, top] {
        let original = s.drawing_scenes.views[&view].drawn.group.as_ref().expect("the view was drawn");
        let copied = scratch.drawing_scenes.views[&view].drawn.group.as_ref().expect("the scratch copy kept the view");
        assert!(same_group(original, copied), "view {view} must share the drawn group");
        let deep_clone = Arc::new((**original).clone());
        assert!(!same_group(original, &deep_clone), "a deep clone must fail the pointer check");
    }

    let original = s.drawing_scenes.dimensions[&dimension].drawn.group.as_ref().expect("the dimension was drawn");
    let copied = scratch.drawing_scenes.dimensions[&dimension].drawn.group.as_ref().expect("the scratch copy kept the dimension");
    assert!(same_group(original, copied), "the dimension must share its drawn group");
    let deep_clone = Arc::new((**original).clone());
    assert!(!same_group(original, &deep_clone), "a deep clone of a dimension must fail the pointer check");
}

/// The copy a background export runs on ([`Session::scratch_as_shown`]) exports a sheet as the
/// session does: a drawing that isn't deferred, drawn at once, also after a view's edit; a
/// deferred drawing after its update, with a view edited since; and one held since its update,
/// with its views' and dimensions' last lines, on the sheet last shown and on another.
#[test]
fn a_held_deferred_drawing_exports_the_same_from_a_scratch_copy() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let svg = |sheet: u64| json!({"sheet": ids::encode(sheet), "format": "svg"});
    // The file and what it leaves out of date; a view drawn here again has its own timings.
    let shown = |reply: &Value| (reply["svg"].clone(), reply["out_of_date"].clone());
    let same = |s: &mut Session, sheet: u64| {
        let there = s.scratch_as_shown().execute("drawing.export", &svg(sheet)).unwrap();
        let here = run(s, "drawing.export", svg(sheet));
        assert_eq!(shown(&there), shown(&here));
        here
    };
    // The front view's bottom edge, so a dimension's last reading is held too.
    front_edge(&mut s, front);
    same(&mut s, sheet);
    // A view edited after the sheet was drawn: the copy draws it and its dimension again.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:4"}}));
    same(&mut s, sheet);
    // A second sheet, with a view of its own.
    run(&mut s, "drawing.sheet.add", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let (other, source) = (d.sheets[1].id, d.sources[0].id);
    let id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(10431)).unwrap();
    let kind = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Top) };
    let settings = ViewOverrides { scale: Some("1:2".parse().unwrap()), ..ViewOverrides::default() };
    let view = View {
        id,
        sheet: other,
        kind,
        place: ViewPlace::At([150.0, 150.0]),
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        label: None,
        rotation: 0.0,
        breaks: None,
        name: String::new(),
    };
    d.add_views([Arc::new(view)]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));

    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "drawing.close", json!({}));
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    run(&mut s, "drawing.open", drawing);
    run(&mut s, "drawing.update", json!({}));
    settled(&mut s, other);
    settled(&mut s, sheet);
    // Updated, so not held: a view edited since draws at once, on the copy too, and its dimension
    // is read again.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:2"}}));
    let here = same(&mut s, sheet);
    assert_eq!(here["out_of_date"].as_array().map_or(0, Vec::len), 0, "drawn: {here}");
    // Held with the drawing open, every line drawn.
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    settled(&mut s, sheet);
    // Sheet 1: its two views and their dimension out of date, the dimension's last reading drawn; the
    // other sheet: its one view.
    for (on, listed, dimensions) in [(sheet, 3, 1), (other, 1, 0)] {
        let here = same(&mut s, on);
        let count = |key: &str| here[key].as_array().map(Vec::len);
        assert_eq!((count("out_of_date"), count("dimensions")), (Some(listed), Some(dimensions)), "held: {here}");
    }
}

/// The block's front bottom edge, 100 long, as a dimension on view `front`.
fn front_edge(s: &mut Session, front: u64) -> u64 {
    let added = run(s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 0]}}}));
    ids::decode(added["dimension"].as_str().unwrap()).unwrap()
}

/// `drawing.export`'s `out_of_date` for `sheet`, views first.
fn listed(s: &mut Session, sheet: u64) -> Vec<Value> {
    let reply = run(s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    reply["out_of_date"].as_array().cloned().unwrap_or_default()
}

/// A deferred drawing closed during a model change keeps its dimensions' last lines as it keeps its
/// views': opened again, held, it shows both as they were and lists both out of date. Updated, the
/// dimension is read again from the model as it is now. Held again with the drawing open, the
/// dimension is listed with its view.
#[test]
fn a_deferred_drawing_closed_during_a_change_keeps_its_dimensions_until_it_is_updated() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let id = front_edge(&mut s, front);
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let before = settled(&mut s, sheet);
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    let open = s.open_drawing.unwrap();
    run(&mut s, "drawing.close", json!({}));
    assert!(s.drawing_scenes.kept.of(open).is_some_and(|kept| kept.dimensions.contains_key(&id)), "kept at the close");
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"length": 120}}));
    run(&mut s, "drawing.open", drawing);

    let held = settled(&mut s, sheet);
    assert_eq!(bytes(&held.scene), bytes(&before.scene), "its last views and dimension");
    let sorted = |ids: &[Value]| {
        let mut ids: Vec<String> = ids.iter().filter_map(|id| id.as_str().map(str::to_string)).collect();
        ids.sort();
        ids
    };
    let out = listed(&mut s, sheet);
    assert_eq!(out.len(), 3, "the views, then the dimension: {out:?}");
    assert_eq!((sorted(&out[..2]), &out[2]), (sorted(&[json!(ids::encode(front)), json!(ids::encode(top))]), &json!(ids::encode(id))));

    run(&mut s, "drawing.update", json!({}));
    let now = settled(&mut s, sheet);
    assert_eq!(bytes(&now.scene), bytes(&built(&s, sheet).scene), "read again: 120 long");
    assert_ne!(bytes_of(group_of(&now.scene, id)), bytes_of(group_of(&before.scene, id)));
    assert!(listed(&mut s, sheet).is_empty());

    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    let out = listed(&mut s, sheet);
    assert_eq!(out.len(), 3, "the views and the dimension, held with the drawing open: {out:?}");
    assert_eq!(out[2], json!(ids::encode(id)));
}

/// A model change made with the drawing open (the model is no longer locked while one is) marks
/// its views out of date exactly as one made while it was closed: a deferred drawing keeps its last
/// lines and lists its views and their dimension out of date until Update reads the model again; an
/// automatic one lists every view out of date until the page draws them.
#[test]
fn a_model_change_with_the_drawing_open_marks_its_views_out_of_date() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let id = front_edge(&mut s, front);
    let open = s.open_drawing;
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let before = settled(&mut s, sheet);
    assert!(listed(&mut s, sheet).is_empty());
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"length": 120}}));
    assert_eq!(s.open_drawing, open, "the drawing stays open");

    let held = settled(&mut s, sheet);
    assert_eq!(bytes(&held.scene), bytes(&before.scene), "its last views and dimension");
    let mut views: Vec<Value> = listed(&mut s, sheet);
    assert_eq!(views.len(), 3, "the views, then the dimension: {views:?}");
    assert_eq!(views.pop(), Some(json!(ids::encode(id))));
    views.sort_by_key(|v| v.as_str().map(str::to_string));
    let mut expected = vec![json!(ids::encode(front)), json!(ids::encode(top))];
    expected.sort_by_key(|v| v.as_str().map(str::to_string));
    assert_eq!(views, expected);

    run(&mut s, "drawing.update", json!({}));
    let now = settled(&mut s, sheet);
    assert_eq!(bytes(&now.scene), bytes(&built(&s, sheet).scene), "read again: 120 long");
    assert!(listed(&mut s, sheet).is_empty());

    run(&mut s, "drawing.set", json!({"updates": "automatic"}));
    settled(&mut s, sheet);
    assert!(all_are(&status_of(&mut s).1, "current"));
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"length": 90}}));
    assert!(all_are(&status_of(&mut s).1, "out_of_date"), "a model edit with the drawing open marks every view");
}

/// A dimension gone while its drawing was closed (a checkpoint from before it was added, restored) is
/// not shown, listed or kept when the drawing opens again, held.
#[test]
fn a_dimension_gone_while_its_drawing_was_closed_is_not_shown_or_kept() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let without = settled(&mut s, sheet);
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    let id = front_edge(&mut s, front);
    settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    run(&mut s, "drawing.open", drawing);
    let reopened = settled(&mut s, sheet);
    assert_eq!(bytes(&reopened.scene), bytes(&without.scene));
    assert!(!listed(&mut s, sheet).contains(&json!(ids::encode(id))));
    assert!(!s.drawing_scenes.dimensions.contains_key(&id));
}

/// A held deferred drawing closed, its model changed and opened again exports from the copy a
/// background export runs on as the session does, before anything reads its sheet: its views' and
/// its dimension's kept lines, out of date. The copy goes first, as a file export does, since the
/// session's own export takes the kept lines back.
#[test]
fn a_reopened_held_drawing_exports_the_same_from_a_scratch_copy_before_its_sheet_is_read() {
    let (mut s, sheet, [front, _]) = front_and_top();
    front_edge(&mut s, front);
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    run(&mut s, "drawing.open", drawing);
    let svg = json!({"sheet": ids::encode(sheet), "format": "svg"});
    let there = s.scratch_as_shown().execute("drawing.export", &svg).unwrap();
    let here = run(&mut s, "drawing.export", svg);
    assert_eq!(here["out_of_date"].as_array().map(Vec::len), Some(3), "held, its two views' and its dimension's last lines: {here}");
    assert_eq!((&there["svg"], &there["out_of_date"]), (&here["svg"], &here["out_of_date"]));
}

/// `drawing.update` on a drawing that follows the model changes nothing, and draws nothing itself.
#[test]
fn updating_an_automatic_drawing_changes_nothing() {
    let (mut s, sheet, _) = front_and_top();
    let doc = s.doc.clone();
    assert_eq!(run(&mut s, "drawing.update", json!({}))["waiting"], 2);
    assert_eq!(s.drawing_scenes.projections, 0);
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert!(settled(&mut s, sheet).stale.is_empty());
}

/// Opened again after a model change, with a view's scale changed too, a drawing shows its last
/// lines, out of date, until each view is drawn; then it draws as the built scene does.
#[test]
fn a_drawing_opened_after_a_change_shows_its_last_lines_until_drawn() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    let before = settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    run(&mut s, "drawing.open", drawing);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:4"}}));
    let reopened = extract(&mut s, sheet).unwrap();
    assert_eq!(reopened.stale.len(), 2);
    for id in [front, top] {
        assert_eq!(bytes_of(group_of(&reopened.scene, id)), bytes_of(group_of(&before.scene, id)), "{id}");
    }
    let now = settled(&mut s, sheet);
    assert_eq!((bytes(&now.scene), s.drawing_scenes.projections), (bytes(&built(&s, sheet).scene), 2));
}

/// A drawing's kept lines go with it: deleted, nothing of it is kept, views or dimensions.
#[test]
fn a_deleted_drawings_lines_are_not_kept() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let drawing = s.open_drawing.unwrap();
    front_edge(&mut s, front);
    settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    let kept = |s: &Session| s.drawing_scenes.kept.of(drawing).map(|kept| (kept.views.len(), kept.dimensions.len()));
    assert_eq!(kept(&s), Some((2, 1)));
    run(&mut s, "drawing.delete", json!({"drawing": ids::encode(drawing)}));
    assert_eq!(kept(&s), None);
}

/// A set with nothing to show has no key, so a view drawn from it always draws again.
#[test]
fn nothing_to_show_has_no_source_key() {
    assert_eq!(SourceKey::of(&Err(Unmeasured::NoBodies), std::iter::empty()), None);
}

/// A view whose lines would take the sheet past a paper scene's records fails and is left out;
/// a view after it that fits is still drawn, up to the limit exactly. A title block's records are
/// kept for it, though it is drawn after the views.
#[test]
fn a_view_past_the_sheets_records_leaves_out_only_itself() {
    let (s, sheet, _) = front_and_top();
    let d = s.drawing("test").unwrap().clone();
    // One stroke of `n` pieces: n + 2 records with its group.
    let lines = |n: usize| {
        let path = (0..n).map(|i| Seg2::Line { a: Vec2::new(i as f64 * 1e-3, 0.0), b: Vec2::new((i + 1) as f64 * 1e-3, 0.0) }).collect();
        let items = vec![Item::Stroke { path, closed: false, width_mm: 0.5, pattern: None }];
        Drawn {
            uncut_bodies: None,
            tessellation_failure: None,
            hatches: Vec::new(),
            unhatched: Vec::new(),
            group: Some(Arc::new(Group { object: n as u64, kind: ObjectKind::View, items })),
            status: Status::Drawn,
            stats: None,
            boundary: None,
            plane_box: None,
            unbroken: None,
            frame: None,
            middle: Vec2::ZERO,
            owners: None,
            why: None,
            chord_mm: None,
            fonts: Vec::new(),
            holes: Holes::default(),
            cuts_nothing: false,
        }
    };
    for title_block in [None, Some(solidcraft_geom::title_block::default_block())] {
        let record = Sheet { title_block, ..(**d.sheets.iter().find(|x| x.id == sheet).unwrap()).clone() };
        let (empty, ..) = assemble_for_test(&record, Projection::Third, &labels(&record), &[], &[], std::iter::empty::<(u64, Vec2, Drawn)>())
            .unwrap()
            .finish()
            .unwrap();
        assert_eq!(empty.groups.len(), if record.title_block.is_some() { 4 } else { 3 });
        // The block's text and its fonts count too.
        let fonts = |scene: &Scene| Scene::new(scene.size_mm, Vec::new()).font_records_beyond(&scene.fonts);
        let left = MAX_RECORDS - empty.groups.iter().map(Group::records).sum::<usize>() - fonts(&empty);
        // The first leaves 20 records; the second needs 32; the third takes the last 20.
        let views = [lines(left - 22), lines(30), lines(18)];
        let centre = Vec2::new(100.0, 100.0);
        let views = views.iter().enumerate().map(|(i, v)| (i as u64, centre, v));
        let (scene, states, ..) = assemble_for_test(&record, Projection::Third, &labels(&record), &[], &[], views).unwrap().finish().unwrap();
        let statuses: Vec<&'static str> = states.iter().map(|v| v.status.name()).collect();
        assert_eq!(statuses, ["drawn", "failed", "drawn"]);
        // Each view's own count, the refused one's too.
        assert_eq!(states.iter().map(|v| v.records).collect::<Vec<_>>(), [Some(left - 20), Some(32), Some(20)]);
        let records = scene.groups.iter().map(Group::records).sum::<usize>() + fonts(&scene);
        assert_eq!((scene.groups.len(), records), (empty.groups.len() + 2, MAX_RECORDS));
        assert!(matches!(&states[1].status, Status::Failed(why) if why.contains("put it on another sheet")), "{:?}", states[1]);
        // It says what the view needs and what the sheet holds, so it reads as the sheet being full.
        let said = format!("its lines need 32 records and the sheet already holds {} of a paper scene's {MAX_RECORDS}:", MAX_RECORDS - 20);
        assert!(matches!(&states[1].status, Status::Failed(why) if why.starts_with(&said)), "{:?}", states[1]);
    }
}

/// A view at 200:1 asks the mesh for chords no finer than its floor, so it is drawn rather than
/// refused for a chord it has no setting for.
#[test]
fn a_view_past_100_to_1_is_drawn_with_a_coarser_chord() {
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "200:1"}}));
    let scene = built(&s, sheet);
    let front = scene.views.iter().find(|v| v.view == front).unwrap();
    assert_eq!(front.status, Status::Drawn, "{front:?}");
}

/// Seeded mixes of moves, setting changes, undos, redos, extracts and steps: once nothing is
/// waiting, the provider's scene is always the built one, byte for byte.
#[test]
fn seeded_edits_and_steps_always_end_at_the_built_scene() {
    let pick = |seed: u64, salt: u64, n: u64| ((seed ^ salt).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33) % n;
    for seed in 1..=24u64 {
        let (mut s, sheet, [front, top]) = front_and_top();
        let dimension = top_edge(&mut s, front);
        let edit =
            |s: &mut Session, view: u64, set: Value| s.execute("drawing.view.edit", &json!({"view": ids::encode(view), "set": set})).map(|_| ());
        for i in 0..12u64 {
            let along = 100.0 + 10.0 * pick(seed, 100 + i, 10) as f64;
            let scale = ["1:1", "1:2", "1:5"][pick(seed, 200 + i, 3) as usize];
            let tangent_edges = ["hide", "show"][pick(seed, 300 + i, 2) as usize];
            // Refused edits (nothing to undo, say) change nothing, which the end still checks.
            let _ = match pick(seed, i, 10) {
                0 => edit(&mut s, front, json!({"place": {"at": [along, 150.0]}})),
                1 => edit(&mut s, top, json!({"place": {"aligned": along + 100.0}})),
                2 => edit(&mut s, front, json!({"scale": scale})),
                3 => edit(&mut s, top, json!({"tangent_edges": tangent_edges})),
                4 => s.execute("edit.undo", &json!({})).map(|_| ()),
                5 => s.execute("edit.redo", &json!({})).map(|_| ()),
                6 => {
                    let source = [json!({"occurrences": [[]]}), json!(null)][pick(seed, 400 + i, 2) as usize].clone();
                    edit(&mut s, top, json!({"source": source}))
                }
                7 => {
                    step(&mut s);
                    Ok(())
                }
                8 => {
                    s.execute("drawing.dimension.edit", &json!({"dimension": ids::encode(dimension), "set": {"offset_mm": along / 10.0}})).map(|_| ())
                }
                _ => extract(&mut s, sheet).map(drop),
            };
        }
        let end = settled(&mut s, sheet);
        assert!(end.stale.is_empty(), "seed {seed}");
        let at_once = built(&s, sheet);
        assert_eq!(bytes(&end.scene), bytes(&at_once.scene), "seed {seed}");
        assert_eq!(&*end.objects, at_once.objects.as_slice(), "seed {seed}");
        assert_eq!(end.dimensions, at_once.dimensions, "seed {seed}");
        assert_eq!(run(&mut s, "drawing.status", json!({}))["waiting"], json!(0), "seed {seed}");
    }
}

/// Two parts, each a 20 x 20 x 10 box: `Under` at the origin and `Over` moved 10 along X and 10 up, so
/// they span x 0..30 and z 0..20. The design and `Over`'s occurrence.
fn under_and_over() -> (Session, u64) {
    let mut design = Session::default();
    let mut part = |name: &str, body: &str| {
        let occurrence = run(&mut design, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap();
        run(&mut design, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": body, "operation": "new"}));
        run(&mut design, "component.activate", json!({"component": 0}));
        occurrence
    };
    part("Under", "BodyUnder");
    let over = part("Over", "BodyOver");
    run(&mut design, "occurrence.move", json!({"occurrence": over, "translate": [10, 0, 10]}));
    (design, over)
}

/// Setting a part as reference evaluates nothing, yet the views of it are out of date: its lines
/// join the reference parts', so no longer hide what is under them or stop at its own extents.
#[test]
fn a_change_of_reference_parts_redraws_the_views() {
    let (design, over) = under_and_over();
    let (mut s, sheet, [front, top]) = front_and_top_of(design);
    let before = settled(&mut s, sheet);
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let in_the_model = |s: &mut Session, id: &str, p: Value| {
        run(s, "drawing.close", json!({}));
        run(s, id, p);
        run(s, "drawing.open", drawing.clone());
    };
    in_the_model(&mut s, "occurrence.bom_type", json!({"occurrence": over, "bom_type": "reference"}));
    let stale = extract(&mut s, sheet).unwrap().stale;
    assert!(stale.len() == 2 && stale.contains(&front) && stale.contains(&top), "{stale:?}");
    let after = settled(&mut s, sheet);
    assert_ne!(bytes(&before.scene), bytes(&after.scene));
    let thin = |scene: &Scene| {
        let items = scene.groups.iter().filter(|g| g.kind == ObjectKind::View).flat_map(|g| &g.items);
        items.filter(|i| matches!(i, Item::Stroke { width_mm, .. } if *width_mm == LineKind::Thin.width_mm(LineGroup::DEFAULT))).count()
    };
    assert_eq!(thin(&before.scene), 0);
    assert!(thin(&after.scene) > 0);
    let scene = built(&s, sheet);
    assert_eq!(bytes(&scene.scene), bytes(&after.scene), "the provider and a build draw one thing");
    // Undone, the views draw again, as they were; redone, as they were then.
    in_the_model(&mut s, "edit.undo", json!({}));
    assert_eq!(extract(&mut s, sheet).unwrap().stale.len(), 2);
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
    in_the_model(&mut s, "edit.redo", json!({}));
    assert_eq!(extract(&mut s, sheet).unwrap().stale.len(), 2);
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&after.scene));
    // Set on its component, it draws the same.
    in_the_model(&mut s, "occurrence.bom_type", json!({"occurrence": over, "bom_type": null}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
    in_the_model(&mut s, "component.metadata.set", json!({"component": "Over", "bom_type": "reference"}));
    assert_eq!(extract(&mut s, sheet).unwrap().stale.len(), 2);
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&after.scene));
    // A saved view takes the setting: the reference part now covers what is under it.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"reference_hides_model": true}}));
    assert_ne!(bytes(&settled(&mut s, sheet).scene), bytes(&after.scene));
}

/// A sheet's line group draws its views and dimensions again in that group's widths: at 0.7 a
/// visible edge is 0.7 wide, a reference part's edge 0.35, its hidden edges 0.35 dashed 12 and 3
/// widths, a dimension's lines 0.35, also when it alone is drawn again. `build` and the provider
/// draw one thing, and the 0.5 group chosen again, or followed again, gives back today's bytes.
#[test]
fn a_change_of_line_group_redraws_the_views_in_its_widths() {
    let mut design = Session::default();
    let mut part = |name: &str, body: &str| {
        let occurrence = run(&mut design, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap();
        run(&mut design, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": body, "operation": "new"}));
        run(&mut design, "component.activate", json!({"component": 0}));
        occurrence
    };
    part("Front", "BodyFront");
    let behind = part("Behind", "BodyBehind");
    run(&mut design, "occurrence.move", json!({"occurrence": behind, "translate": [10, 10, 0]}));
    run(&mut design, "occurrence.bom_type", json!({"occurrence": behind, "bom_type": "reference"}));
    let (mut s, sheet, [front, top]) = front_and_top_of(design);
    let shown_whole = json!({"reference_style": "visible_hidden", "reference_shown_percent": 100});
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": shown_whole}));
    let added = run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": {"linear": {"a": [0, 0, 10], "b": [20, 0, 10]}}}));
    let dimension = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    // Exercise the same line-group replay with reference parts, dashes and a dimension.
    s.drawing_scenes.width_min_bytes = Some(0);
    let before = settled(&mut s, sheet);
    let projection = projection_for_width(&s, front);
    let set = |s: &mut Session, group: Value| run(s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "line_group": group}));
    set(&mut s, json!("0.7"));
    let stale = extract(&mut s, sheet).unwrap().stale;
    assert!(stale.len() == 2 && stale.contains(&front) && stale.contains(&top), "{stale:?}");
    let after = settled(&mut s, sheet);
    assert!(Arc::ptr_eq(&projection, &projection_for_width(&s, front)));
    let strokes = |group: &Group| {
        let mut found: Vec<(f64, Option<Vec<f64>>)> = group
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { width_mm, pattern, .. } => Some((*width_mm, pattern.as_ref().map(|p| p.lengths_mm.clone()))),
                _ => None,
            })
            .collect();
        found.sort_by(|a, b| a.partial_cmp(b).unwrap());
        found.dedup();
        found
    };
    let group = LineGroup::Mm0_7;
    let (wide, narrow) = (LineKind::Visible.width_mm(group), LineKind::Thin.width_mm(group));
    let dashes = LineKind::Hidden.dashes_mm(group).unwrap().to_vec();
    assert_eq!((wide, narrow, LineKind::Hidden.width_mm(group)), (0.7, 0.35, 0.35));
    assert_eq!(strokes(group_of(&after.scene, front)), [(narrow, None), (narrow, Some(dashes)), (wide, None)]);
    assert_eq!(strokes(group_of(&after.scene, dimension)), [(narrow, None)]);
    assert_eq!(bytes(&built(&s, sheet).scene), bytes(&after.scene), "the provider and a build draw one thing");
    // A dimension drawn again on its own keeps its view's group.
    run(&mut s, "drawing.dimension.edit", json!({"dimension": ids::encode(dimension), "set": {"offset_mm": 15.0}}));
    assert_eq!(strokes(group_of(&settled(&mut s, sheet).scene, dimension)), [(narrow, None)]);
    run(&mut s, "edit.undo", json!({}));
    set(&mut s, json!("0.5"));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
    set(&mut s, Value::Null);
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
}

/// A sheet's reply with text keeps to its schema: its runs, the font they name, and never the font's
/// bytes.
#[test]
fn a_replys_text_and_fonts_keep_to_its_schema() {
    let style = solidcraft_sketch::TextStyle::default();
    let (runs, fonts) = solidcraft_sketch::paper_text("⌀12", None, "", Vec2::new(20.0, 30.0), 3.5, 0.5, &style).unwrap().unwrap();
    let items = runs.into_iter().map(Item::Text).collect();
    let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![Group { object: 1, kind: ObjectKind::View, items }]);
    scene.add_fonts(fonts);
    scene.validate().unwrap();
    let reply = SheetSceneResult {
        sheet: "s".into(),
        scene: SheetPaperScene(scene),
        views: Vec::new(),
        objects: Vec::new(),
        dimensions: Vec::new(),
        sketches: Vec::new(),
        fills: Vec::new(),
        notes: Vec::new(),
        annotation_failures: Vec::new(),
        auto_marks: Vec::new(),
        balloons: Vec::new(),
        tables: Vec::new(),
        tags: Vec::new(),
        out_of_date: Vec::new(),
        param_warnings: Vec::new(),
    };
    let reply = serde_json::to_value(reply).unwrap();
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let items = reply["scene"]["groups"][0]["items"].as_array().unwrap();
    let fonts = reply["scene"]["fonts"].as_array().unwrap();
    assert_eq!((items.len(), fonts.len()), (2, 2));
    assert_ne!(items[0]["font"], items[1]["font"]);
    for item in items {
        assert_eq!(item["kind"], json!("text"));
        assert!(fonts.iter().any(|font| font["id"] == item["font"]));
    }
    assert!(fonts.iter().all(|font| font.get("bytes").is_none()));
}

/// A run of text moves with its group: its start moves, and nothing else changes.
#[test]
fn text_moves_with_its_group() {
    let run = TextRun {
        font: [0; 32],
        scale: 0.005,
        origin: Vec2::new(1.0, 2.0),
        angle: 0.5,
        slant: 0.2,
        glyphs: vec![],
        text: String::new(),
        clusters: vec![],
        rtl: false,
    };
    let group = Group { object: 1, kind: ObjectKind::View, items: vec![Item::Text(run.clone())] };
    let Item::Text(placed) = &moved(&group, Vec2::new(10.0, 20.0)).items[0] else { panic!("a run") };
    assert_eq!(placed, &TextRun { origin: Vec2::new(11.0, 22.0), ..run });
}

/// A saved view's reference_shown_percent redraws that view alone, grows its boundary on the reference
/// part's side, leaves the model's strokes where they were, and goes back with an undo.
#[test]
fn a_saved_views_reference_shown_percent_grows_only_what_it_should() {
    let (mut design, over) = under_and_over();
    run(&mut design, "occurrence.bom_type", json!({"occurrence": over, "bom_type": "reference"}));
    let (mut s, sheet, [_, top]) = front_and_top_of(design);
    let strokes = |scene: &Scene, reference: bool| {
        let items = scene.groups.iter().filter(|g| g.kind == ObjectKind::View).flat_map(|g| &g.items);
        let thin = |i: &&Item| matches!(i, Item::Stroke { width_mm, .. } if *width_mm == LineKind::Thin.width_mm(LineGroup::DEFAULT));
        let mut drawn: Vec<String> = items.filter(|i| matches!(i, Item::Stroke { .. }) && thin(i) == reference).map(|i| format!("{i:?}")).collect();
        drawn.sort();
        drawn
    };
    let before = settled(&mut s, sheet);
    let boundary = |s: &mut Session| run(s, "drawing.view.inspect", json!({"view": ids::encode(top)}))["boundary_mm"].clone();
    let (min, max) = {
        let b = boundary(&mut s);
        (b["min"].clone(), b["max"].clone())
    };
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"reference_shown_percent": 100}}));
    assert_eq!(extract(&mut s, sheet).unwrap().stale, [top]);
    let after = settled(&mut s, sheet);
    assert_eq!(strokes(&before.scene, false), strokes(&after.scene, false), "the model stays where it is");
    assert_ne!(strokes(&before.scene, true), strokes(&after.scene, true));
    let grown = boundary(&mut s);
    assert_eq!(grown["min"], min, "the side it doesn't pass stays");
    assert_ne!(grown["max"], max);
    assert_eq!(bytes(&built(&s, sheet).scene), bytes(&after.scene), "the provider and a build draw one thing");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
}

fn near(b: &Aabb2, min: [f64; 2], max: [f64; 2]) -> bool {
    (b.min - Vec2::from(min)).len() < 1e-9 && (b.max - Vec2::from(max)).len() < 1e-9
}

/// A sheet's objects are its border, once, then each view by id. At 2:1 the block's front view is
/// 200 x 40 mm round (150, 150) and its top view 200 x 100 mm round (150, 220); each draws up to its
/// boundary, and inspect says the same boundary. The command answers them beside the scene, not in
/// it, as its schema says.
#[test]
fn a_sheets_objects_say_where_each_one_is() {
    let (mut s, sheet, [front, top]) = front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "2:1"}}));
    let objects = built(&s, sheet).objects;
    let named: Vec<(u64, ObjectKind)> = objects.iter().map(|o| (o.object, o.kind)).collect();
    let by_id = [front.min(top), front.max(top)];
    assert_eq!(named, [(sheet, ObjectKind::DrawingBorder), (by_id[0], ObjectKind::View), (by_id[1], ObjectKind::View)]);
    let border = objects[0];
    assert_eq!(border.boundary_mm, None);
    assert!(
        border.bounds_mm.min.x >= 0.0 && border.bounds_mm.min.y >= 0.0 && border.bounds_mm.max.x <= 420.0 && border.bounds_mm.max.y <= 297.0,
        "{border:?}"
    );
    for (id, min, max) in [(front, [50.0, 130.0], [250.0, 170.0]), (top, [50.0, 170.0], [250.0, 270.0])] {
        let object = objects[if id == by_id[0] { 1 } else { 2 }];
        assert!(near(&object.bounds_mm, min, max), "{object:?}");
        assert!(near(&object.boundary_mm.unwrap(), min, max), "{object:?}");
        let inspected = run(&mut s, "drawing.view.inspect", json!({"view": ids::encode(id)}));
        let corner = |at: &str| Vec2::new(inspected["boundary_mm"][at][0].as_f64().unwrap(), inspected["boundary_mm"][at][1].as_f64().unwrap());
        assert!(
            (corner("min") - object.boundary_mm.unwrap().min).len() < 1e-9 && (corner("max") - object.boundary_mm.unwrap().max).len() < 1e-9,
            "{inspected}"
        );
    }
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!((&reply["objects"][1]["object"], &reply["objects"][1]["kind"]), (&json!(ids::encode(by_id[0])), &json!("view")), "{reply}");
    assert_eq!(reply["objects"][0].get("boundary_mm"), None, "{reply}");
    assert_eq!(reply["scene"].get("objects"), None, "{reply}");
}

/// A view that can't be drawn can still be picked: a failed one by its boundary, and a placeholder by
/// the 20 x 20 mm round its centre.
#[test]
fn a_view_with_no_lines_is_an_object_at_its_boundary() {
    let (mut s, sheet, [front, top]) = front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"visual_style": "shaded"}}));
    let object = |s: &Session, id: u64| built(s, sheet).objects.into_iter().find(|o| o.object == id).unwrap();
    let failed = object(&s, top);
    assert!(near(&failed.bounds_mm, [125.0, 207.5], [175.0, 232.5]) && failed.boundary_mm == Some(failed.bounds_mm), "{failed:?}");
    for level in 0..=MAX_PLACEMENT_DEPTH as u64 + 1 {
        nest(&mut s, level);
    }
    let held = object(&s, front);
    assert!(near(&held.bounds_mm, [140.0, 140.0], [160.0, 160.0]) && held.boundary_mm == Some(held.bounds_mm), "{held:?}");
}

/// What draws nothing on paper is no object: a note on the sheet whose one field has no value is in
/// the scene's notes, drawn, but not among its objects, so nothing picks it and `drawing.scene` never
/// answers a box with no corners. The note beside it that prints a word is an object.
#[test]
fn a_note_that_prints_nothing_is_no_object() {
    let (mut s, sheet, _) = front_and_top();
    let note = |s: &mut Session, at: [f64; 2], content: Value| {
        let added = run(s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": at, "content": content}));
        ids::decode(added["note"].as_str().unwrap()).unwrap()
    };
    let empty = note(&mut s, [20.0, 20.0], json!([{"field": {"source": "component", "key": "part_number"}}]));
    let printed = note(&mut s, [20.0, 40.0], json!("General"));
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{}", reply["objects"]);
    let shown = built(&s, sheet);
    let notes: Vec<u64> = shown.objects.iter().filter(|o| o.kind == ObjectKind::Note).map(|o| o.object).collect();
    assert_eq!(notes, [printed], "{:?}", shown.objects);
    assert!(shown.notes.iter().any(|n| n.note == empty && n.drawn), "{:?}", shown.notes);
}

/// A view's box holds what it draws, whatever that is, and one that drew nothing stands at its
/// boundary rather than at an empty box.
#[test]
fn a_views_box_is_what_it_draws() {
    let (s, ..) = front_and_top();
    let record = s.drawing("test").unwrap().sheets[0].clone();
    let (centre, boundary) = (Vec2::new(100.0, 100.0), Aabb2 { min: Vec2::new(-30.0, -20.0), max: Vec2::new(30.0, 20.0) });
    let rect = Aabb2 { min: Vec2::new(1.0, 2.0), max: Vec2::new(5.0, 7.0) };
    let corners = [rect.min, Vec2::new(rect.max.x, rect.min.y), rect.max, Vec2::new(rect.min.x, rect.max.y)];
    let segs = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    let fill = Item::Fill { region: Region2 { outer: Loop2 { segs }, holes: Vec::new() } };
    let picture = Item::Picture(Picture { source: 1, rect, opacity: 1.0, clip: None });
    let moved = [101.0, 102.0];
    let moved_to = [105.0, 107.0];
    for (items, min, max) in [(vec![], [70.0, 80.0], [130.0, 120.0]), (vec![fill], moved, moved_to), (vec![picture], moved, moved_to)] {
        let drawn = Drawn {
            uncut_bodies: None,
            tessellation_failure: None,
            hatches: Vec::new(),
            unhatched: Vec::new(),
            group: Some(Arc::new(Group { object: 7, kind: ObjectKind::View, items })),
            status: Status::Drawn,
            stats: None,
            boundary: Some(boundary),
            plane_box: None,
            unbroken: None,
            frame: None,
            middle: Vec2::ZERO,
            owners: None,
            why: None,
            chord_mm: None,
            fonts: Vec::new(),
            holes: Holes::default(),
            cuts_nothing: false,
        };
        let (_, _, objects, _, _, _) =
            assemble_for_test(&record, Projection::Third, &labels(&record), &[], &[], [(7, centre, &drawn)].into_iter()).unwrap().finish().unwrap();
        let object = objects.iter().find(|o| o.object == 7).unwrap();
        assert!(near(&object.bounds_mm, min, max), "{object:?}");
    }
}

/// The provider lists a view once it is drawn, moves its bounds with it and projects nothing for
/// that, and a view gone from the drawing is gone from the list.
#[test]
fn the_providers_objects_follow_its_views() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let first = extract(&mut s, sheet).unwrap();
    assert_eq!(first.objects.iter().map(|o| o.object).collect::<Vec<_>>(), [sheet], "only what is drawn so far");
    let drawn = settled(&mut s, sheet);
    let at = |view: &SheetView, id: u64| view.objects.iter().find(|o| o.object == id).copied().unwrap();
    let before = at(&drawn, front);
    let projections = s.drawing_scenes.projections;
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [160.0, 150.0]}}}));
    let moved = settled(&mut s, sheet);
    assert_eq!(s.drawing_scenes.projections, projections, "a move draws nothing");
    let by = Vec2::new(10.0, 0.0);
    assert!(near(&at(&moved, front).bounds_mm, (before.bounds_mm.min + by).into(), (before.bounds_mm.max + by).into()), "{moved:?}");
    assert!(
        near(&at(&moved, top).bounds_mm, (at(&drawn, top).bounds_mm.min + by).into(), (at(&drawn, top).bounds_mm.max + by).into()),
        "the view lined up with it goes along"
    );
    assert_eq!(&*moved.objects, built(&s, sheet).objects.as_slice());
}

/// `drawing.status`, matching its schema, and each view's status word by id.
fn status_of(s: &mut Session) -> (Value, BTreeMap<u64, String>) {
    let reply = run(s, "drawing.status", json!({}));
    let schema = output_schema_for::<crate::schema::drawing_scene::DrawingStatusResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let words = reply["views"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (ids::decode(v["view"].as_str().unwrap()).unwrap(), v["status"].as_str().unwrap().to_string()));
    let words = words.collect();
    (reply, words)
}

/// Every word of `words` is `word`.
fn all_are(words: &BTreeMap<u64, String>, word: &str) -> bool {
    !words.is_empty() && words.values().all(|w| w == word)
}

/// A view never drawn is out of date; `step` draws it and it is current. A model edit marks every
/// view; a move marks none, and neither does its undo; a change of a setting marks the view and
/// those following it. Reading draws nothing and changes nothing.
#[test]
fn status_says_which_views_are_out_of_date() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "out_of_date"), "{reply}");
    assert_eq!(reply["waiting"], json!(2), "{reply}");
    extract(&mut s, sheet).unwrap();
    step(&mut s);
    // A step draws the lowest id first, and the seeded ids needn't put the front view there.
    let (first, second) = if front < top { (front, top) } else { (top, front) };
    let (reply, words) = status_of(&mut s);
    assert_eq!((words[&first].as_str(), words[&second].as_str()), ("current", "out_of_date"), "{reply}");
    assert_eq!(reply["waiting"], json!(1), "{reply}");
    settled(&mut s, sheet);
    let (doc, projections) = (s.doc.clone(), s.drawing_scenes.projections);
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "current"), "{reply}");
    assert_eq!(reply["waiting"], json!(0), "{reply}");
    assert!(Arc::ptr_eq(&doc, &s.doc) && s.drawing_scenes.projections == projections, "reading draws nothing");

    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [160.0, 150.0]}}}));
    assert!(all_are(&status_of(&mut s).1, "current"), "a move marks none");
    run(&mut s, "edit.undo", json!({}));
    assert!(all_are(&status_of(&mut s).1, "current"), "nor its undo");

    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"tangent_edges": "show"}}));
    let words = status_of(&mut s).1;
    assert_eq!((words[&front].as_str(), words[&top].as_str()), ("current", "out_of_date"));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:5"}}));
    assert!(all_are(&status_of(&mut s).1, "out_of_date"), "the view following it too");
    settled(&mut s, sheet);

    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert!(all_are(&status_of(&mut s).1, "out_of_date"), "a model edit marks every view");
}

/// [`front_and_top`], still automatic, after the block's length becomes 160 mm. Inspect shows both
/// paper boundaries at that length. This is not the sheet page, and status is not read: a view that
/// nothing has rebuilt yet may still be out of date.
fn automatic_views_after_the_block_lengthens() -> (Session, u64, [u64; 2]) {
    let (mut s, sheet, [front, top]) = front_and_top();
    assert_eq!(run(&mut s, "drawing.inspect", json!({}))["updates"], "automatic");
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"length": 160}}));
    // The block is 160 x 50 x 20 mm along X, Y and Z. Both views are at 1:2, so one model millimetre
    // is 0.5 mm on paper. The front view is centred at (150, 150): paper size 160/2 by 20/2 = 80 x 10,
    // boundary (150 ± 40, 150 ± 5) = (110, 145) to (190, 155). The top view keeps that scale, lined
    // up at y 220: paper size 160/2 by 50/2 = 80 x 25, boundary (150 ± 40, 220 ± 12.5) = (110, 207.5)
    // to (190, 232.5).
    let boundary = |s: &mut Session, view: u64| run(s, "drawing.view.inspect", json!({"view": ids::encode(view)}))["boundary_mm"].clone();
    let is_box = |got: &Value, min: [f64; 2], max: [f64; 2]| {
        let corner = |at: &str| Vec2::new(got[at][0].as_f64().unwrap(), got[at][1].as_f64().unwrap());
        (corner("min") - Vec2::from(min)).len() < 1e-6 && (corner("max") - Vec2::from(max)).len() < 1e-6
    };
    let (front_box, top_box) = (boundary(&mut s, front), boundary(&mut s, top));
    assert!(is_box(&front_box, [110.0, 145.0], [190.0, 155.0]), "front followed the length: {front_box}");
    assert!(is_box(&top_box, [110.0, 207.5], [190.0, 232.5]), "top followed the length: {top_box}");
    (s, sheet, [front, top])
}

/// Every view is current, none is waiting, and the drawing is not held.
fn rebuilt_views_are_current(s: &mut Session) {
    let (reply, words) = status_of(s);
    assert!(all_are(&words, "current"), "{reply}");
    assert_eq!(reply["waiting"], json!(0), "{reply}");
    assert!(reply.get("held").is_none() || reply["held"] == json!(false), "{reply}");
}

/// Once an export has rebuilt an automatic drawing's views for the model as it is, `drawing.status`
/// says they are current. No sheet page is opened.
#[test]
fn status_is_current_after_an_export_rebuilds_the_views() {
    let (mut s, sheet, _) = automatic_views_after_the_block_lengthens();
    let reply = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert!(reply["svg"].as_str().is_some_and(|svg| svg.contains("<svg")), "{reply}");
    rebuilt_views_are_current(&mut s);
}

/// Once `drawing.scene` has rebuilt that sheet, status says the same: it does not stay stale until a
/// sheet page is shown.
#[test]
fn status_is_current_after_drawing_scene_rebuilds_the_views() {
    let (mut s, sheet, _) = automatic_views_after_the_block_lengthens();
    run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    rebuilt_views_are_current(&mut s);
}

/// A failed or placeholder view always says why, and a view on another sheet is out of date until
/// its own sheet is drawn, with that sheet's id.
#[test]
fn status_says_why_a_view_has_no_lines() {
    let (mut s, sheet, [front, top]) = front_and_top();
    not_drawable_yet(&mut s, top);
    settled(&mut s, sheet);
    let (reply, words) = status_of(&mut s);
    assert_eq!((words[&front].as_str(), words[&top].as_str()), ("current", "failed"), "{reply}");
    let failed = reply["views"].as_array().unwrap().iter().find(|v| v["status"] == "failed").unwrap();
    assert!(failed["reason"].as_str().unwrap().contains(NOT_DRAWABLE_YET), "{reply}");
    assert_eq!(failed["sheet"], json!(ids::encode(sheet)), "{reply}");

    run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"visual_style": null, "pose": null}}));
    run(&mut s, "drawing.view.move_to_sheet", json!({"view": ids::encode(top), "sheet": "Other", "break_alignment": true}));
    settled(&mut s, sheet);
    let (reply, words) = status_of(&mut s);
    assert_eq!((words[&front].as_str(), words[&top].as_str()), ("current", "out_of_date"), "{reply}");
    let other = s.drawing("test").unwrap().sheets.iter().find(|x| x.id != sheet).unwrap().id;
    let moved = reply["views"].as_array().unwrap().iter().find(|v| v["view"] == json!(ids::encode(top))).unwrap();
    assert_eq!(moved["sheet"], json!(ids::encode(other)), "{reply}");

    for level in 0..=MAX_PLACEMENT_DEPTH as u64 + 1 {
        nest(&mut s, level);
    }
    settled(&mut s, sheet);
    let reply = status_of(&mut s).0;
    let held = reply["views"].as_array().unwrap().iter().find(|v| v["view"] == json!(ids::encode(front))).unwrap();
    assert_eq!(held["status"], json!("placeholder"), "{reply}");
    assert!(!held["reason"].as_str().unwrap().is_empty(), "{reply}");
}

/// A view that drew but didn't fit its sheet's scene is failed, as that scene left it, until it is
/// drawn again: a scene older than the last drawing is not trusted.
#[test]
fn status_takes_what_the_last_scene_left_out_until_a_view_draws_again() {
    let (mut s, sheet, [front, top]) = front_and_top();
    settled(&mut s, sheet);
    let fitted = overfill(&mut s, top);
    extract(&mut s, sheet).unwrap();
    let (reply, words) = status_of(&mut s);
    assert_eq!((words[&front].as_str(), words[&top].as_str()), ("current", "failed"), "{reply}");
    let failed = reply["views"].as_array().unwrap().iter().find(|v| v["status"] == "failed").unwrap();
    assert!(failed["reason"].as_str().unwrap().contains("put it on another sheet"), "{reply}");

    // Drawn again since that scene, and it fits: its own drawing says where it stands.
    let cache = &mut s.drawing_scenes;
    cache.serial += 1;
    let entry = cache.views.get_mut(&top).unwrap();
    entry.drawn = fitted;
    entry.serial = cache.serial;
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "current"), "{reply}");
}

/// A scene counts only for its own sheet as that sheet is now: a view moved off the sheet whose
/// scene left it out, and a view left there when another goes, each read their own drawing again.
#[test]
fn status_takes_a_scene_only_for_its_sheet_as_it_is() {
    let failed_on_its_sheet = |s: &mut Session, top: u64| {
        let (reply, words) = status_of(s);
        assert_eq!(words[&top], "failed", "{reply}");
    };
    let (mut s, sheet, [_, top]) = front_and_top();
    settled(&mut s, sheet);
    overfill(&mut s, top);
    extract(&mut s, sheet).unwrap();
    failed_on_its_sheet(&mut s, top);
    run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
    run(&mut s, "drawing.view.move_to_sheet", json!({"view": ids::encode(top), "sheet": "Other", "break_alignment": true}));
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "current"), "moved, it no longer has the old sheet's advice: {reply}");

    let (mut s, sheet, [front, top]) = front_and_top();
    settled(&mut s, sheet);
    overfill(&mut s, top);
    extract(&mut s, sheet).unwrap();
    failed_on_its_sheet(&mut s, top);
    run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
    run(&mut s, "drawing.view.move_to_sheet", json!({"view": ids::encode(front), "sheet": "Other", "break_alignment": true}));
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "current"), "its sheet changed since that scene: {reply}");
}

/// Gives `view` a drawing of lines past a paper scene's records on their own (drawn, but no sheet
/// holds them), as if just drawn; returns the drawing it had.
fn overfill(s: &mut Session, view: u64) -> Drawn {
    let cache = &mut s.drawing_scenes;
    cache.serial += 1;
    let serial = cache.serial;
    let entry = cache.views.get_mut(&view).unwrap();
    let path = (0..MAX_RECORDS).map(|i| Seg2::Line { a: Vec2::new(i as f64 * 1e-3, 0.0), b: Vec2::new((i + 1) as f64 * 1e-3, 0.0) }).collect();
    let items = vec![Item::Stroke { path, closed: false, width_mm: 0.5, pattern: None }];
    let group = Group { object: view, kind: ObjectKind::View, items };
    entry.serial = serial;
    std::mem::replace(
        &mut entry.drawn,
        Drawn {
            uncut_bodies: None,
            group: Some(Arc::new(group)),
            status: Status::Drawn,
            stats: None,
            boundary: None,
            plane_box: None,
            unbroken: None,
            frame: None,
            middle: Vec2::ZERO,
            owners: None,
            why: None,
            tessellation_failure: None,
            hatches: Vec::new(),
            unhatched: Vec::new(),
            chord_mm: None,
            fonts: Vec::new(),
            holes: Holes::default(),
            cuts_nothing: false,
        },
    )
}

/// Each dimension's word is the one inspect uses: read, then lost when its body goes, with why. Its
/// view not drawn yet, it isn't either: it is out of date. A parameter status takes nothing, and
/// needs a drawing open.
#[test]
fn status_says_where_each_dimension_stands() {
    let (mut s, _, [front, _]) = front_and_top();
    let added = run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}}));
    let reply = status_of(&mut s).0;
    assert_eq!(reply["dimensions"], json!([{"dimension": added["record"]["id"], "status": "ok", "out_of_date": true}]), "{reply}");
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    assert!(s.execute("drawing.status", &json!({})).is_err(), "no drawing open");
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.delete", json!({"feature": block.to_string()}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let reply = status_of(&mut s).0;
    let lost = &reply["dimensions"][0];
    assert_eq!(lost["status"], json!("lost"), "{reply}");
    assert!(!lost["why"].as_str().unwrap().is_empty(), "{reply}");
    assert!(s.execute("drawing.status", &json!({"sheet": "x"})).is_err());
}

/// The dimensions a `drawing.status` reply says are out of date, by id, in its order.
fn out_of_date_dimensions(reply: &Value) -> Vec<Value> {
    let dimensions = reply["dimensions"].as_array().unwrap().iter();
    dimensions.filter(|d| d["out_of_date"] == json!(true)).map(|d| d["dimension"].clone()).collect()
}

/// A deferred drawing, its front view marked by `mark` (a dimension or a note on it), updated and
/// drawn, then closed while `change` runs on the model and opened again: the session, its sheet and
/// the mark.
fn held_after(mark: fn(&mut Session, u64) -> u64, change: impl FnOnce(&mut Session)) -> (Session, u64, u64) {
    let (mut s, sheet, [front, _]) = front_and_top();
    let id = mark(&mut s, front);
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    settled(&mut s, sheet);
    with_the_model(&mut s, change);
    (s, sheet, id)
}

/// Updated and drawn, a drawing has nothing out of date, and doesn't hold.
fn nothing_waits_once_updated(s: &mut Session, sheet: u64) {
    run(s, "drawing.update", json!({}));
    settled(s, sheet);
    let (reply, words) = status_of(s);
    assert!(all_are(&words, "current") && out_of_date_dimensions(&reply).is_empty() && reply.get("held").is_none(), "{reply}");
}

/// A deferred drawing held by a model change lists, beside its views out of date, their dimension:
/// the sheet shows its last reading too, as `drawing.export` lists it.
#[test]
fn status_lists_a_held_views_dimensions_with_it() {
    let (mut s, sheet, id) = held_after(front_edge, |s| {
        let block = s.doc.features[0].id;
        run(s, "timeline.edit", json!({"feature": block.to_string(), "set": {"length": 120}}));
    });
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "out_of_date"), "{reply}");
    assert_eq!((&reply["held"], &reply["waiting"]), (&json!(true), &json!(2)), "{reply}");
    assert_eq!(out_of_date_dimensions(&reply), [json!(ids::encode(id))], "{reply}");
    assert_eq!(out_of_date_dimensions(&reply), listed(&mut s, sheet)[2..], "as the export lists it, after the views");
    nothing_waits_once_updated(&mut s, sheet);
}

/// A change that shows the same (a sketch: a new world state, no new body) leaves a held drawing's
/// views current, but not their dimension, read from the model before it: listed out of date, with
/// the drawing held though no view waits, as `drawing.export` lists it.
#[test]
fn status_lists_dimensions_out_of_date_whose_views_are_current() {
    let (mut s, sheet, id) = held_after(front_edge, |s| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Note"}));
        run(s, "sketch.finish", json!({}));
    });
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "current"), "{reply}");
    assert_eq!((&reply["held"], &reply["waiting"]), (&json!(true), &json!(0)), "{reply}");
    assert_eq!(out_of_date_dimensions(&reply), [json!(ids::encode(id))], "{reply}");
    assert_eq!(out_of_date_dimensions(&reply), listed(&mut s, sheet), "as the export lists it");
    nothing_waits_once_updated(&mut s, sheet);
}

/// The same change, with a note on the front view's edge and no dimension: the note was read from the
/// model before it, so the drawing is held though no view waits, as `drawing.export` lists the note;
/// `dimensions` lists none out of date, as it lists dimensions only.
#[test]
fn status_holds_for_a_note_out_of_date_whose_view_is_current() {
    let edge_note = |s: &mut Session, front: u64| view_note(s, front, Some([50.0, 0.0, 0.0]), [60.0, 40.0], json!("Deburr"));
    let (mut s, sheet, note) = held_after(edge_note, |s| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Note"}));
        run(s, "sketch.finish", json!({}));
    });
    let (reply, words) = status_of(&mut s);
    assert!(all_are(&words, "current") && out_of_date_dimensions(&reply).is_empty(), "{reply}");
    assert_eq!((&reply["held"], &reply["waiting"]), (&json!(true), &json!(0)), "{reply}");
    assert_eq!(listed(&mut s, sheet), [json!(ids::encode(note))], "as the export lists it");
    nothing_waits_once_updated(&mut s, sheet);
}

/// A dimension of the block's top front edge on view `view`, 10 from it; its id.
fn top_edge(s: &mut Session, view: u64) -> u64 {
    let added = run(s, "drawing.dimension.add", json!({"view": ids::encode(view), "kind": {"linear": {"a": [0, 0, 20], "b": [100, 0, 20]}}}));
    ids::decode(added["dimension"].as_str().unwrap()).unwrap()
}

/// `id`'s group in `scene`.
fn group_of(scene: &Scene, id: u64) -> &Group {
    scene.groups.iter().find(|g| g.object == id).unwrap()
}

/// A dimension draws after the views, at paper size and on its view: the top edge of the block at
/// 1:2, centred at (150, 150), has its tips 50 apart, 10 above the edge. `build` and the provider
/// give the same bytes, and its place is listed with the scene's other objects.
#[test]
fn a_dimension_is_drawn_after_the_views_on_the_sheet() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let id = top_edge(&mut s, front);
    let built = built(&s, sheet);
    let group = group_of(&built.scene, id);
    assert_eq!(group.kind, ObjectKind::Dimension);
    assert_eq!(built.scene.groups.last().map(|g| g.object), Some(id));
    let tips: Vec<Vec2> = group
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Fill { region } => Some(region.outer.segs[0].start()),
            _ => None,
        })
        .collect();
    assert_eq!(tips.len(), 2);
    assert!(((tips[0].x - tips[1].x).abs() - 50.0).abs() < 1e-9, "{tips:?}");
    assert!(tips.iter().all(|t| (t.y - 165.0).abs() < 1e-9), "{tips:?}");
    let object = built.objects.iter().find(|o| o.object == id).unwrap();
    assert_eq!(object.kind, ObjectKind::Dimension);
    assert_eq!(
        built.dimensions,
        vec![DimensionState { dimension: id, view: front, status: solidcraft_doc::drawing::dimension::Status::Ok, drawn: true, why: None }]
    );
    let provided = settled(&mut s, sheet);
    assert_eq!(bytes(&provided.scene), bytes(&built.scene));
    assert_eq!(&*provided.objects, built.objects.as_slice());
    assert_eq!(provided.dimensions, built.dimensions);
    assert!(provided.stale_dimensions.is_empty());
}

/// The id under `key` in a command's reply.
fn id_in(reply: Value, key: &str) -> u64 {
    ids::decode(reply[key].as_str().unwrap()).unwrap()
}

/// Every kind of group `drawings` draws, on one sheet, paints as the code put them in by hand before
/// paint bands (#4890): the border, an image, the views by id (shaded, the top view following the
/// front, each picture inside its view's group), the view's dimension and the note below it, the
/// sheet's own note, then the title block with its logo. `build` and the provider give the same bytes.
#[test]
fn todays_sheets_paint_every_kind_in_the_same_order() {
    let folder = crate::tests::Folder::new("paint-every-kind");
    let (mut s, sheet, [front, top]) = front_and_top();
    let file = folder.path("red-blue.png");
    std::fs::write(&file, crate::drawing_pictures::tests::red_blue()).unwrap();
    let block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block}));
    run(&mut s, "drawing.title_block.logo", json!({"cell": "legal_owner", "file": file}));
    let image = id_in(run(&mut s, "drawing.image.add", json!({"sheet": ids::encode(sheet), "file": file, "rect_mm": [10, 20, 35, 33]})), "image");
    // The sheet's note is added first, so its id doesn't put it last.
    let general =
        id_in(run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": [20, 40], "content": "General"})), "note");
    let dimension = top_edge(&mut s, front);
    let on_front =
        id_in(run(&mut s, "drawing.note.add", json!({"anchor": {"view": ids::encode(front)}, "at": [0, -20], "content": "Front"})), "note");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "shaded"}}));

    let mut views = [front, top];
    views.sort_unstable();
    let mut expected: Vec<(u64, ObjectKind)> = border(&s, sheet).iter().map(|g| (g.object, g.kind)).collect();
    expected.push((image, ObjectKind::SheetImage));
    expected.extend(views.map(|view| (view, ObjectKind::View)));
    expected.extend([(dimension, ObjectKind::Dimension), (on_front, ObjectKind::Note)]);
    expected.extend([(general, ObjectKind::Note), (sheet, ObjectKind::TitleBlock)]);
    let built = built(&s, sheet);
    assert_eq!(built.scene.groups.iter().map(|g| (g.object, g.kind)).collect::<Vec<_>>(), expected);
    let pictures = |group: &Group| group.items.iter().filter(|item| matches!(item, Item::Picture(_))).count();
    let block = built.scene.groups.last().unwrap();
    assert!(views.iter().all(|view| pictures(group_of(&built.scene, *view)) > 0) && pictures(block) == 1, "pictures inside their groups");
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built.scene));
}

/// Each placement is picked within its saved rectangle. Overlap follows the shared hit rule:
/// the smaller box wins, then the image painted last, even when both use the same file.
#[test]
fn sheet_image_hits_follow_the_placement_rectangle_and_paint_order() {
    let (mut s, sheet, _) = front_and_top();
    let folder = crate::tests::Folder::new("pick-sheet-images");
    let file = folder.path("red-blue.png");
    std::fs::write(&file, crate::drawing_pictures::tests::red_blue()).unwrap();
    let mut add =
        |rect: [i32; 4]| id_in(run(&mut s, "drawing.image.add", json!({"sheet": ids::encode(sheet), "file": file, "rect_mm": rect})), "image");
    let big = add([30, 50, 90, 90]);
    let first = add([40, 60, 65, 75]);
    let second = add([40, 60, 65, 75]);
    let built = built(&s, sheet);
    let cached = settled(&mut s, sheet);
    assert_eq!(&*cached.objects, built.objects.as_slice());
    let painted: Vec<_> = built.scene.groups.iter().filter(|group| group.kind == ObjectKind::SheetImage).map(|g| g.object).collect();
    let objects: Vec<_> = built.objects.iter().filter(|object| object.kind == ObjectKind::SheetImage).collect();
    assert_eq!(objects.iter().map(|one| one.object).collect::<Vec<_>>(), painted);
    assert_eq!(objects.len(), 3);
    for one in objects {
        let expected = if one.object == big { ([30., 50.], [90., 90.]) } else { ([40., 60.], [65., 75.]) };
        assert_eq!(one.bounds_mm, Aabb2 { min: Vec2::from(expected.0), max: Vec2::from(expected.1) });
    }
    let top = *painted.iter().rev().find(|id| **id == first || **id == second).unwrap();
    let pick = |x, y| hit(&built.objects, Vec2::new(x, y), 0.0).map(|object| object.object);
    assert_eq!(pick(41.0, 61.0), Some(top));
    assert_eq!(pick(35.0, 55.0), Some(big));
    assert_eq!(pick(29.0, 55.0), None);
}

/// Groups paint by their band, not by when they join (#4890): a sheet's note that joins before a
/// view's dimension and note still paints after them, so the scene is `build`'s, byte for byte, and
/// the sheet's objects are listed in the same order, as `hit` reads them.
#[test]
fn a_sheet_note_paints_over_view_annotations_whatever_order_they_join_in() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let dimension = top_edge(&mut s, front);
    let on_front =
        id_in(run(&mut s, "drawing.note.add", json!({"anchor": {"view": ids::encode(front)}, "at": [0, -20], "content": "Front"})), "note");
    let note = id_in(run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": [20, 40], "content": "General"})), "note");
    let d = s.drawing("test").unwrap().clone();
    let (record, on) = (sheet_of(&d, sheet).unwrap(), views_on(&s, &d, sheet).unwrap());
    let shown = crate::drawing_view::shown(&s);
    let lettering = Lettering::of(&s, &d);
    let (text, _) = block_text(record, &lettering, (d.dates, d.prints_as_saved), (&[], &[]), true).unwrap();
    let (notes, _) = sheet_texts(&s, &d, sheet, &lettering, true);
    let prepared = PreparedBodies::default();
    let drawn = on.iter().map(|(id, view, centre)| (*id, *centre, draw(&s, &[], &shown, &[], &prepared, None, *id, view)));
    let mut assembly = assemble_for_test(record, d.projection, &text, &[], &[], drawn).unwrap();
    let frames: BTreeMap<_, _> = assembly.placed.iter().map(|(view, (frame, _))| (*view, *frame)).collect();
    let line_group = |view: u64| on.iter().find(|(id, ..)| *id == view).map(|(_, v, _)| v.line_group.value);
    let wanted = dimensions_on(&d, on.iter().map(|(id, ..)| *id));
    let dimensions =
        draw_dimensions(&s, None, &d, &wanted, |view| Some((*frames.get(&view)?, line_group(view)?.into())), |_| ViewShape::default(), true);
    // The other way round from `build`: the sheet's note joins first.
    assembly.add_sheet_texts(&notes);
    assembly.add_dimensions(dimensions.iter());
    let (scene, _, objects, ..) = assembly.finish().unwrap();
    let ours = |object: &u64| [dimension, on_front, note].contains(object);
    let painted: Vec<u64> = scene.groups.iter().map(|g| g.object).filter(ours).collect();
    assert_eq!(painted, [dimension, on_front, note]);
    assert_eq!(objects.iter().map(|o| o.object).filter(ours).collect::<Vec<_>>(), painted, "objects in paint order");
    let built = built(&s, sheet);
    assert_eq!((bytes(&scene), &objects), (bytes(&built.scene), &built.objects));
}

/// Moving a view moves its dimensions, the same bytes moved, with no projection and no new read. An
/// edit of one dimension reads that one alone, and projects nothing.
#[test]
fn a_moved_view_moves_its_dimensions_and_an_edit_reads_one() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let id = top_edge(&mut s, front);
    let other = run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": {"linear": {"a": [0, 0, 0], "b": [0, 0, 20]}}}));
    let other = ids::decode(other["dimension"].as_str().unwrap()).unwrap();
    let before = settled(&mut s, sheet);
    let (projections, serial) = (s.drawing_scenes.projections, s.drawing_scenes.dimensions[&other].serial);

    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [170.0, 130.0]}}}));
    let after = settled(&mut s, sheet);
    assert_eq!(s.drawing_scenes.projections, projections, "a move projects nothing");
    assert_eq!(s.drawing_scenes.dimensions[&other].serial, serial, "and reads nothing");
    assert_eq!(bytes_of(group_of(&after.scene, id)), bytes_of(&moved(group_of(&before.scene, id), Vec2::new(20.0, -20.0))));

    run(&mut s, "drawing.dimension.edit", json!({"dimension": ids::encode(id), "set": {"offset_mm": 20.0}}));
    let edited = settled(&mut s, sheet);
    assert_eq!(s.drawing_scenes.projections, projections, "an edit projects nothing");
    assert_eq!(s.drawing_scenes.dimensions[&other].serial, serial, "the other dimension isn't read");
    assert_ne!(bytes_of(group_of(&edited.scene, id)), bytes_of(group_of(&after.scene, id)));
    assert_eq!(bytes(&edited.scene), bytes(&built(&s, sheet).scene));
}

fn bytes_of(group: &Group) -> String {
    serde_json::to_string(group).unwrap()
}

/// The block with a hole 12 across through its front, and a dimension of the hole on the front view:
/// the session, the sheet, the view, the dimension and the drawing's id.
fn holed() -> (Session, u64, u64, u64, String) {
    let (mut s, sheet, [front, _]) = front_and_top();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let cut = json!({"radius": 6, "height": 52, "base": [50, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"], "name": "Hole"});
    run(&mut s, "solid.cylinder", cut);
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let added = run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": {"radial": {"edge": [56, 0, 10]}}}));
    (s, sheet, front, ids::decode(added["dimension"].as_str().unwrap()).unwrap(), drawing)
}

/// The hole deleted, with the drawing closed as a model edit has it.
fn delete_hole(s: &mut Session, drawing: &str) {
    run(s, "drawing.close", json!({}));
    run(s, "timeline.delete", json!({"feature": "Hole"}));
    run(s, "drawing.open", json!({"drawing": drawing}));
}

/// A dimension whose view isn't drawn isn't drawn and says so. A lost one has no lines, is listed,
/// and leaves the sheet drawn; undo finds it again, the same bytes. A model edit that moves what it
/// measures moves its lines.
#[test]
fn a_lost_dimension_leaves_the_sheet_drawn_and_is_listed() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let on_top = top_edge(&mut s, top);
    not_drawable_yet(&mut s, top);
    let view_failed = settled(&mut s, sheet);
    let held = view_failed.dimensions.iter().find(|d| d.dimension == on_top).unwrap();
    assert!(!held.drawn && held.why.as_deref() == Some("its view isn't drawn"), "{held:?}");
    assert!(view_failed.scene.groups.iter().all(|g| g.object != on_top));
    assert_eq!(bytes(&view_failed.scene), bytes(&built(&s, sheet).scene));

    // Taller: the view is drawn again first, then its dimension, at the new place.
    let id = top_edge(&mut s, front);
    let before = settled(&mut s, sheet);
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let view = extract(&mut s, sheet).unwrap();
    assert!(view.stale.contains(&front) && view.stale_dimensions.is_empty(), "the views first");
    assert_ne!(bytes_of(group_of(&settled(&mut s, sheet).scene, id)), bytes_of(group_of(&before.scene, id)));

    let (mut s, sheet, front, id, drawing) = holed();
    let before = settled(&mut s, sheet);
    delete_hole(&mut s, &drawing);
    let lost = settled(&mut s, sheet);
    let state = lost.dimensions.iter().find(|d| d.dimension == id).unwrap();
    assert!(!state.drawn && matches!(state.status, solidcraft_doc::drawing::dimension::Status::Lost(..)), "{state:?}");
    assert!(lost.scene.groups.iter().all(|g| g.object != id));
    assert!(lost.scene.groups.iter().any(|g| g.object == front), "the sheet is still drawn");
    assert_eq!(bytes(&lost.scene), bytes(&built(&s, sheet).scene));

    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let again = settled(&mut s, sheet);
    assert_eq!(bytes_of(group_of(&again.scene, id)), bytes_of(group_of(&before.scene, id)), "found again, drawn the same");
}

/// A dimension past a paper scene's records is left out and says so, and the rest of the sheet is
/// still drawn. So is one whose lines no paper scene holds.
#[test]
fn a_dimension_past_the_scenes_limits_is_left_out_and_says_why() {
    let (s, sheet, [front, _]) = front_and_top();
    let d = s.drawing("test").unwrap().clone();
    let record = sheet_of(&d, sheet).unwrap();
    let group = |items| Group { object: front, kind: ObjectKind::View, items };
    let view = Drawn {
        uncut_bodies: None,
        tessellation_failure: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        group: Some(Arc::new(group(Vec::new()))),
        status: Status::Drawn,
        stats: None,
        boundary: None,
        plane_box: None,
        unbroken: None,
        frame: Some(ViewFrame::new(cad_values::Plane::XY, "1:1".parse().unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap()),
        middle: Vec2::ZERO,
        owners: None,
        why: None,
        chord_mm: None,
        fonts: Vec::new(),
        holes: Holes::default(),
        cuts_nothing: false,
    };
    let mut assembly =
        assemble_for_test(record, Projection::Third, &labels(record), &[], &[], std::iter::once((front, Vec2::new(100.0, 100.0), view))).unwrap();
    let stroke = |to: Vec2| Item::Stroke { path: vec![Seg2::Line { a: Vec2::ZERO, b: to }], closed: false, width_mm: 0.25, pattern: None };
    let dimension = |id, items| DrawnDimension {
        dimension: id,
        view: front,
        kind: ObjectKind::Dimension,
        row: None,
        status: solidcraft_doc::drawing::dimension::Status::Ok,
        group: Some(Arc::new(Group { object: id, kind: ObjectKind::Dimension, items })),
        fonts: Vec::new(),
        why: None,
        pending: false,
        tip_mm: None,
        layout: Default::default(),
        neighbours: Vec::new(),
    };
    let too_many = dimension(1, vec![stroke(Vec2::X); MAX_RECORDS + 1]);
    let off_paper = dimension(2, vec![stroke(Vec2::new(1e9, 0.0))]);
    let fits = dimension(3, vec![stroke(Vec2::X)]);
    assembly.add_dimensions([&too_many, &off_paper, &fits].into_iter());
    let (scene, _, objects, states, _, _) = assembly.finish().unwrap();
    assert!(!states[0].drawn && states[0].why.as_deref().is_some_and(|w| w.contains("records")), "{:?}", states[0]);
    assert!(!states[1].drawn && states[1].why.is_some(), "{:?}", states[1]);
    assert!(states[2].drawn && states[2].why.is_none(), "{:?}", states[2]);
    assert!(scene.groups.iter().any(|g| g.object == 3) && !scene.groups.iter().any(|g| g.object == 1 || g.object == 2));
    assert!(objects.iter().any(|o| o.object == 3 && o.kind == ObjectKind::Dimension));
}

/// A plate's projected rims leave enough room on the sheet for all its diameter callouts.
#[test]
fn a_perforated_plate_sheet_fits_all_its_diameter_dimensions() {
    use solidcraft_doc::drawing::dimension::{LabelKind, ModelEdge, Resolved, TextPlace};
    use solidcraft_kernel::api::Vec3;

    const HOLES: usize = 1_500;
    let (s, sheet, [front, top]) = front_and_top();
    let drawing = s.drawing("test").unwrap();
    let record = sheet_of(drawing, sheet).unwrap();
    let frame = ViewFrame::new(Plane::XY, "1:1".parse().unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap();
    let centre = |i: usize| Vec2::new(2.0 + 2.0 * (i % 39) as f64, 2.0 + 2.0 * (i / 39) as f64);
    let view = |id, items| Drawn {
        uncut_bodies: None,
        group: Some(Arc::new(Group { object: id, kind: ObjectKind::View, items })),
        status: Status::Drawn,
        stats: None,
        boundary: None,
        plane_box: None,
        unbroken: None,
        frame: Some(frame),
        middle: Vec2::ZERO,
        owners: None,
        why: None,
        tessellation_failure: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        chord_mm: None,
        fonts: Vec::new(),
        holes: Holes::default(),
        cuts_nothing: false,
    };
    let stroke = |path| Item::Stroke { path, closed: true, width_mm: 0.5, pattern: None };
    let circles = (0..HOLES).map(|i| stroke(vec![Seg2::Arc { center: centre(i), radius: 0.5, start: 0.0, sweep: std::f64::consts::TAU }])).collect();
    let ellipses = (0..HOLES)
        .map(|i| {
            let at = |j| {
                let a = std::f64::consts::TAU * f64::from(j % 38) / 38.0;
                centre(i) + Vec2::new(0.5 * a.det_cos(), 0.3 * a.det_sin())
            };
            stroke((0..38).map(|j| Seg2::Line { a: at(j), b: at(j + 1) }).collect())
        })
        .collect();
    let views = [(top, Vec2::new(70.0, 70.0), view(top, circles)), (front, Vec2::new(190.0, 70.0), view(front, ellipses))];
    let mut assembly = assemble_for_test(record, drawing.projection, &labels(record), &[], &[], views.into_iter()).unwrap();
    assert!(assembly.states.iter().all(|view| matches!(view.status, Status::Drawn)));
    let view_records = assembly.records;
    let lettering = PaperFonts::new(&drawing.font, &drawing.language, true);
    let dimensions: Vec<_> = (0..HOLES)
        .map(|i| {
            let id = 10_000 + i as u64;
            let dimension = Dimension {
                id,
                view: top,
                kind: DimensionKind::Radial {
                    edge: ModelEdge { body: "Plate".into(), origin_feature: 1, name: format!("rim {i}"), path: vec![] },
                    diameter: true,
                    linear: None,
                },
                offset_mm: 10.0,
                text: TextPlace::Centred,
                decimals: 2,
                override_text: None,
                tolerance: None,
                role: Default::default(),
                last_good: None,
                from_model: None,
                tolerance_from: None,
                first_end: None,
                second_end: None,
                extension_from_point: false,
                extension_beside_round: false,
                text_height: None,
                text_direction: None,
                length_format: None,
                alternate_unit: None,
            };
            let at = |x| Vec3::new(centre(i).x + x, centre(i).y, 0.0);
            let resolved = Resolved {
                status: dimension::Status::Ok,
                measured: None,
                text: Some("⌀1.00 THRU".into()),
                number: Some("⌀1.00".into()),
                label: Some(LabelKind::Diameter),
                tolerance: None,
                shows: Default::default(),
                followed: None,
                second_line: None,
                warnings: vec![],
                members: vec![],
                origin: "0".into(),
                exact: true,
                points: vec![at(0.0), at(0.5), at(-0.5), at(0.5)],
                reach: [Vec::new(), Vec::new()],
            };
            let paper = crate::drawing_dimension_paper::paper_group(
                &dimension,
                &resolved,
                &frame,
                0.0,
                None,
                LineGroup::DEFAULT,
                [EndStyle::default(); 2],
                crate::drawing_dimension_paper::TextDirection::of(drawing),
                &lettering,
                Default::default(),
                crate::drawing_dimension_paper::text_height_mm(drawing, &dimension),
            )
            .unwrap();
            DrawnDimension {
                dimension: id,
                view: top,
                kind: ObjectKind::Dimension,
                row: None,
                status: resolved.status,
                group: Some(Arc::new(paper.group)),
                fonts: paper.fonts,
                why: paper.why,
                pending: paper.pending,
                layout: paper.layout,
                neighbours: vec![],
                tip_mm: None,
            }
        })
        .collect();

    let dimension_records: usize = dimensions.iter().map(|dim| dim.group.as_ref().unwrap().records()).sum();
    assembly.add_dimensions(dimensions.iter());
    let records = assembly.records;
    let (scene, _, _, states, _, _) = assembly.finish().unwrap();
    let drawn = states.iter().filter(|state| state.drawn).count();
    eprintln!("placed {drawn}/{HOLES}, views and border {view_records} records, dimensions {dimension_records}, admitted {records}");
    assert_eq!(drawn, HOLES, "views and border {view_records} records, dimensions {dimension_records}, admitted {records}");
    assert!(records <= MAX_RECORDS);
    scene.prepare().unwrap();
}

/// Two dimensions' text shares one font table holding the glyphs of both, a dimension left out adds
/// none of its own, and a font's records count: the group that would pass the limit only with its
/// font is left out. The scene takes what joined.
#[test]
fn dimensions_share_one_font_table_and_one_left_out_adds_nothing() {
    let (s, sheet, [front, _]) = front_and_top();
    let d = s.drawing("test").unwrap().clone();
    // On a sheet whose frame prints no labels: the font table is the dimensions' alone (the frame's
    // zone letters and numbers would add their glyphs to it, #20121).
    let record = &Sheet {
        border: sheet_of(&d, sheet).unwrap().border.map(|b| DrawingBorderProfile { zone_labels: false, ..b }),
        ..sheet_of(&d, sheet).unwrap().clone()
    };
    let frame = ViewFrame::new(cad_values::Plane::XY, "1:1".parse().unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap();
    let view = Drawn {
        uncut_bodies: None,
        tessellation_failure: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        group: Some(Arc::new(Group { object: front, kind: ObjectKind::View, items: Vec::new() })),
        status: Status::Drawn,
        stats: None,
        boundary: None,
        plane_box: None,
        unbroken: None,
        frame: Some(frame),
        middle: Vec2::ZERO,
        owners: None,
        why: None,
        chord_mm: None,
        fonts: Vec::new(),
        holes: Holes::default(),
        cuts_nothing: false,
    };
    let text = |id, text: &str, more: usize| {
        let style = solidcraft_sketch::TextStyle::default();
        let (runs, fonts) = solidcraft_sketch::paper_text(text, None, "", Vec2::ZERO, 3.5, 0.0, &style).unwrap().unwrap();
        let line = Item::Stroke { path: vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::X }], closed: false, width_mm: 0.25, pattern: None };
        let items = runs.into_iter().map(Item::Text).chain(std::iter::repeat_n(line, more)).collect();
        DrawnDimension {
            dimension: id,
            view: front,
            kind: ObjectKind::Dimension,
            row: None,
            status: solidcraft_doc::drawing::dimension::Status::Ok,
            group: Some(Arc::new(Group { object: id, kind: ObjectKind::Dimension, items })),
            fonts,
            why: None,
            pending: false,
            tip_mm: None,
            layout: Default::default(),
            neighbours: Vec::new(),
        }
    };
    let glyphs = |one: &DrawnDimension| one.fonts[0].glyphs.len();
    let (a, b, too_big) = (text(1, "11", 0), text(2, "22", 0), text(3, "77", MAX_RECORDS));
    let shared = glyphs(&a) + glyphs(&b);
    let mut assembly =
        assemble_for_test(record, Projection::Third, &labels(record), &[], &[], std::iter::once((front, Vec2::new(100.0, 100.0), view.clone())))
            .unwrap();
    assembly.add_dimensions([&a, &too_big, &b].into_iter());
    let (scene, _, objects, states, _, _) = assembly.finish().unwrap();
    assert!(states[0].drawn && !states[1].drawn && states[2].drawn, "{states:?}");
    assert_eq!(scene.fonts.len(), 1);
    assert_eq!(scene.fonts[0].glyphs.len(), shared, "its 7 stays out");
    // The text moved with its group, and its box is the box round its glyphs.
    let bounds = objects.iter().find(|o| o.object == 1).unwrap().bounds_mm;
    assert!(bounds.min.x >= 100.0 && bounds.min.y >= 100.0 && bounds.max.y > 102.0 && bounds.max.y < 104.0, "{bounds:?}");

    // Past the limit only with its font's records: its group alone would fit. Without them, it joins.
    let mut assembly =
        assemble_for_test(record, Projection::Third, &labels(record), &[], &[], std::iter::once((front, Vec2::new(100.0, 100.0), view))).unwrap();
    let room = MAX_RECORDS - assembly.records;
    let records = |one: &DrawnDimension| one.group.as_ref().unwrap().records();
    let (bare, per_line) = (text(4, "8", 0), records(&text(4, "8", 1)) - records(&text(4, "8", 0)));
    let fonts = assembly.scene.font_records_beyond(&bare.fonts);
    let over = text(4, "8", (room - records(&bare)) / per_line);
    let fits = text(5, "8", (room - records(&bare) - fonts) / per_line);
    assert!(records(&over) <= room);
    assembly.add_dimensions([&over, &fits].into_iter());
    let (_, _, _, states, _, _) = assembly.finish().unwrap();
    assert!(!states[0].drawn && states[0].why.as_deref().is_some_and(|why| why.contains("records")), "{:?}", states[0]);
    assert!(states[1].drawn, "{:?}", states[1]);
}

/// A dimension's text is in the scene's reply as its schema says, with the font it names and never
/// the font's bytes; `build` and the provider give the same bytes, and an export writes it.
#[test]
fn a_dimensions_text_is_in_the_reply_and_the_export() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let id = top_edge(&mut s, front);
    let reply = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let groups = reply["scene"]["groups"].as_array().unwrap();
    let group = groups.iter().find(|g| g["object"] == json!(id)).unwrap();
    let text = group["items"].as_array().unwrap().iter().find(|item| item["kind"] == json!("text")).unwrap();
    assert_eq!(text["text"], json!("100.00"), "{text}");
    assert_eq!(reply["scene"]["fonts"][0]["id"], text["font"]);
    assert!(reply["scene"]["fonts"][0].get("bytes").is_none());
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
    let exported = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert_eq!(exported["dimensions"][0]["drawn"], json!(true), "{exported}");
}

/// A dimension's text is set in its drawing's language and font, and its lines end as its sheet
/// says: changing any of them reads it again, as changing the units does.
#[test]
fn a_new_language_font_or_end_style_reads_the_dimensions_again() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let id = top_edge(&mut s, front);
    settled(&mut s, sheet);
    assert!(extract(&mut s, sheet).unwrap().stale_dimensions.is_empty());
    let changes = [
        ("drawing.set", json!({"language": "de"})),
        ("drawing.set", json!({"font": solidcraft_sketch::DEFAULT_FONT_FAMILY})),
        ("drawing.sheet.set", json!({"sheet": ids::encode(sheet), "terminator": "oblique"})),
    ];
    for (command, change) in changes {
        run(&mut s, command, change.clone());
        assert_eq!(extract(&mut s, sheet).unwrap().stale_dimensions, vec![id], "{change}");
        let again = settled(&mut s, sheet);
        assert!(again.stale_dimensions.is_empty() && again.dimensions.iter().any(|d| d.dimension == id && d.drawn), "{change}");
    }
}

/// The scene's reply lists its dimensions in its schema, with a dimension's group in the scene, and
/// an export writes the sheet with a lost dimension and reports it.
#[test]
fn replies_list_the_dimensions_and_an_export_reports_a_lost_one() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let id = top_edge(&mut s, front);
    let reply = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!(reply["dimensions"], json!([{"dimension": ids::encode(id), "view": ids::encode(front), "status": "ok", "drawn": true}]));
    let groups = reply["scene"]["groups"].as_array().unwrap();
    assert_eq!(groups.last().unwrap()["kind"], json!("dimension"), "{reply}");
    let exported = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert_eq!(exported["dimensions"][0]["drawn"], json!(true), "{exported}");

    let (mut s, sheet, _, _, drawing) = holed();
    delete_hole(&mut s, &drawing);
    let exported = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert_eq!((&exported["dimensions"][0]["drawn"], &exported["dimensions"][0]["status"]), (&json!(false), &json!("lost")), "{exported}");
    assert!(exported["svg"].as_str().is_some_and(|svg| svg.contains("<svg")), "still written");
}

/// A saved view draws what it shows: with the second copy hidden, one cube's outline, 10 mm across
/// and 40 mm of line, where both copies are 40 mm across. The provider sees the change as it sees
/// any other setting's, and ends at the built scene; a view drawing nothing is left out and says why.
#[test]
fn a_view_draws_what_it_shows() {
    let (mut s, [first, second]) = two_cubes();
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let made = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "scale": "1:1", "position_mm": [150, 150]}));
    let view = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let group = |scene: &Scene| scene.groups.iter().find(|g| g.object == view && g.kind == ObjectKind::View).cloned();
    let across = |scene: &Scene| {
        let (lo, hi, length) = reach(&group(scene).unwrap());
        (hi.x - lo.x, length)
    };

    let both = settled(&mut s, sheet);
    assert!((across(&both.scene).0 - 40.0).abs() < 1e-6, "{:?}", across(&both.scene));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"hide": [[second]]}}));
    let waiting = extract(&mut s, sheet).unwrap();
    assert_eq!((waiting.stale.as_slice(), bytes(&waiting.scene)), ([view].as_slice(), bytes(&both.scene)), "the last lines show until it is drawn");

    let one = settled(&mut s, sheet);
    let (wide, length) = across(&one.scene);
    assert!((wide - 10.0).abs() < 1e-6 && (length - 40.0).abs() < 1e-6, "{wide} {length}");
    assert_eq!(bytes(&one.scene), bytes(&built(&s, sheet).scene));
    let left = group(&one.scene).unwrap();
    let (lo, hi, _) = reach(&left);
    assert!((lo.x - 145.0).abs() < 1e-6 && (hi.x - 155.0).abs() < 1e-6, "its middle on its centre: {lo:?} {hi:?}");

    // The record allows a choice no occurrence is left in; a deleted one comes to the same.
    let mut d = (**s.drawing("test").unwrap()).clone();
    let at = d.views.iter().position(|v| v.id == view).unwrap();
    Arc::make_mut(&mut d.views[at]).settings.occurrences = Some(vec![vec![first]].into());
    Arc::make_mut(&mut d.views[at]).settings.hide = Some(vec![vec![first]].into());
    s.doc_mut().put_drawing(Arc::new(d));
    let scene = built(&s, sheet);
    assert_eq!(scene.views[0].status, Status::Placeholder(Unmeasured::NothingChosen));
    assert!(group(&scene.scene).is_none(), "left out, the sheet still draws");
    assert!(Unmeasured::NothingChosen.to_string().contains("may have been deleted"));
}

/// An object of a scene with `[min, max]` as its box: a view's boundary, or another object's bounds.
fn object_at(object: u64, kind: ObjectKind, min: [f64; 2], max: [f64; 2]) -> SheetObject {
    let b = Aabb2 { min: Vec2::from(min), max: Vec2::from(max) };
    let view = kind == ObjectKind::View;
    SheetObject { object, kind, bounds_mm: if view { Aabb2::EMPTY } else { b }, boundary_mm: view.then_some(b) }
}

/// The smallest box holding the point wins, then the topmost: nested, overlapping and equal boxes,
/// exactly on an edge, within a band and just past it. The sheet's border is never hit, and a point or
/// band that isn't a number hits nothing.
#[test]
fn a_point_hits_the_smallest_box_then_the_topmost() {
    let big = object_at(1, ObjectKind::View, [0.0, 0.0], [100.0, 100.0]);
    let small = object_at(2, ObjectKind::View, [40.0, 40.0], [60.0, 60.0]);
    let dimension = object_at(3, ObjectKind::Dimension, [45.0, 45.0], [55.0, 50.0]);
    let border = object_at(9, ObjectKind::DrawingBorder, [-10.0, -10.0], [500.0, 500.0]);
    let at = |x: f64, y: f64| Vec2::new(x, y);
    let id = |objects: &[SheetObject], p: Vec2, band: f64| hit(objects, p, band).map(|h| h.object);

    let nested = [border, big, small, dimension];
    assert_eq!(id(&nested, at(50.0, 47.0), 0.0), Some(3), "the dimension on the small view");
    assert_eq!(id(&nested, at(50.0, 55.0), 0.0), Some(2));
    assert_eq!(id(&nested, at(10.0, 10.0), 0.0), Some(1));
    assert_eq!(id(&nested, at(200.0, 200.0), 0.0), None, "the border is no object to pick");
    assert_eq!(hit(&nested, at(50.0, 47.0), 0.0).map(|h| h.kind), Some(ObjectKind::Dimension));
    // Whichever order they paint in, the smaller wins.
    assert_eq!(id(&[small, big], at(50.0, 50.0), 0.0), Some(2));
    assert_eq!(id(&[big, small], at(50.0, 50.0), 0.0), Some(2));
    // Two the same size: the one painted last.
    let twin = object_at(4, ObjectKind::View, [40.0, 40.0], [60.0, 60.0]);
    assert_eq!(id(&[small, twin], at(50.0, 50.0), 0.0), Some(4));
    assert_eq!(id(&[twin, small], at(50.0, 50.0), 0.0), Some(2));
    // A box only the band reaches still counts, and the smaller of the two wins.
    assert_eq!(id(&[big, small], at(39.0, 50.0), 2.0), Some(2));

    let on = |p: Vec2, band: f64| hit(&[small], p, band).map(|h| h.on_edge);
    assert_eq!(on(at(40.0, 50.0), 0.0), Some(true), "exactly on an edge, with no band");
    assert_eq!(on(at(60.0, 60.0), 0.0), Some(true), "a corner");
    assert_eq!(on(at(50.0, 50.0), 0.0), Some(false));
    assert_eq!(on(at(39.0, 50.0), 2.0), Some(true), "outside, within the band");
    assert_eq!(on(at(50.0, 62.0), 2.0), Some(true), "outside on the far side, at the band's end");
    assert_eq!(on(at(37.0, 50.0), 2.0), None);
    assert_eq!(on(at(42.0, 50.0), 2.0), Some(true), "inside, within the band");
    assert_eq!(on(at(43.0, 50.0), 2.0), Some(false));

    for (p, band) in [
        (at(f64::NAN, 50.0), 0.0),
        (at(50.0, f64::INFINITY), 0.0),
        (at(50.0, 50.0), f64::NAN),
        (at(50.0, 50.0), f64::INFINITY),
        (at(50.0, 50.0), -1.0),
    ] {
        assert_eq!(on(p, band), None, "{p:?} {band}");
    }
    assert_eq!(hit(&[], at(0.0, 0.0), 0.0), None);

    // Everything there, for a list to choose from: what `hit` finds first, then what is beneath it,
    // an object drawn in two parts once.
    let all = |objects: &[SheetObject], p: Vec2| hits(objects, p, 0.0).iter().map(|h| h.object).collect::<Vec<_>>();
    assert_eq!(all(&nested, at(50.0, 47.0)), [3, 2, 1]);
    assert_eq!(all(&[dimension, small, big, border], at(50.0, 47.0)), [3, 2, 1]);
    assert_eq!(all(&[big, small, twin], at(50.0, 55.0)), [4, 2, 1]);
    assert_eq!(all(&[small, big, small], at(50.0, 55.0)), [2, 1]);
    assert_eq!(all(&nested, at(200.0, 200.0)), [0; 0]);
    assert_eq!(all(&nested, at(f64::NAN, 50.0)), [0; 0]);
}

/// The command answers from the sheet as drawn, evaluating nothing: a view, a dimension on it, and
/// nothing. A view that can't be drawn is still there to pick, and a band below 0, a band that isn't a
/// number and an unknown sheet are refused.
#[test]
fn hit_says_what_is_under_a_point_of_a_sheet() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let dimension = top_edge(&mut s, front);
    let sheet_id = ids::encode(sheet);
    let evaluations = s.evaluations;
    let ask =
        |s: &mut Session, point: [f64; 2], band: f64| run(s, "drawing.scene.hit", json!({"sheet": sheet_id, "point_mm": point, "band_mm": band}));
    let schema = output_schema_for::<crate::schema::drawing_scene::SheetHitResult>();

    let on_view = ask(&mut s, [150.0, 150.0], 0.0);
    assert!(conforms(schema.as_value(), schema.as_value(), &on_view), "{on_view}");
    assert_eq!(on_view["hit"], json!({"object": ids::encode(front), "kind": "view", "on_edge": false}));
    let on_dimension = ask(&mut s, [150.0, 165.0], 0.0);
    assert_eq!((&on_dimension["hit"]["object"], &on_dimension["hit"]["kind"]), (&json!(ids::encode(dimension)), &json!("dimension")));
    assert_eq!(ask(&mut s, [124.5, 150.0], 1.0)["hit"]["on_edge"], json!(true), "just outside the front view's left side, in the band");
    assert_eq!(ask(&mut s, [124.5, 150.0], 0.0)["hit"], Value::Null);
    let nothing = ask(&mut s, [10.0, 10.0], 0.0);
    assert!(conforms(schema.as_value(), schema.as_value(), &nothing), "{nothing}");
    assert_eq!(nothing["hit"], Value::Null);
    assert_eq!(s.evaluations, evaluations);

    not_drawable_yet(&mut s, top);
    assert_eq!(ask(&mut s, [150.0, 220.0], 0.0)["hit"]["object"], json!(ids::encode(top)), "a view that can't be drawn");
    let default_band = run(&mut s, "drawing.scene.hit", json!({"sheet": sheet_id, "point_mm": [150.0, 150.0]}));
    assert_eq!(default_band["hit"]["object"], json!(ids::encode(front)));
    for band in [json!(-1.0), Value::Null, json!("2")] {
        let p = json!({"sheet": sheet_id, "point_mm": [150.0, 150.0], "band_mm": band});
        assert!(s.execute("drawing.scene.hit", &p).is_err(), "{band}");
    }
    assert!(s.execute("drawing.scene.hit", &json!({"sheet": "no such", "point_mm": [0.0, 0.0]})).is_err());
    assert!(s.execute("drawing.scene.hit", &json!({"sheet": sheet_id, "point_mm": [0.0]})).is_err());
}

/// A model change with the drawing open marks the view, and its old lines keep their old dimensions
/// until the one step that swaps both: at no step do new dimensions sit on old lines or old ones on
/// new. The dimension's points land on the view's new lines, and a dimension's own edit projects
/// nothing.
#[test]
fn a_views_dimensions_swap_with_its_lines() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let id = top_edge(&mut s, front);
    let drawing = ids::encode(s.open_drawing.unwrap());
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "drawing.close", json!({}));
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let old = settled(&mut s, sheet);
    // Back to 20 tall, with the drawing open.
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));

    let waiting = extract(&mut s, sheet).unwrap();
    assert_eq!(bytes_of(group_of(&waiting.scene, id)), bytes_of(group_of(&old.scene, id)), "the old lines keep the old dimension");
    assert_eq!(bytes_of(group_of(&waiting.scene, front)), bytes_of(group_of(&old.scene, front)));

    // A step at a time, until the front view is drawn: until then its dimension stays on its old lines.
    let one = loop {
        step(&mut s);
        let mid = extract(&mut s, sheet).unwrap();
        if !mid.stale.contains(&front) {
            break mid;
        }
        assert_eq!(bytes_of(group_of(&mid.scene, id)), bytes_of(group_of(&old.scene, id)), "the old lines keep the old dimension");
    };
    let new = built(&s, sheet);
    assert_ne!(bytes_of(group_of(&old.scene, front)), bytes_of(group_of(&new.scene, front)), "the model changed the view");
    assert_eq!(bytes_of(group_of(&one.scene, front)), bytes_of(group_of(&new.scene, front)));
    assert_eq!(bytes_of(group_of(&one.scene, id)), bytes_of(group_of(&new.scene, id)), "and its dimension in the same swap");
    assert!(one.stale_dimensions.is_empty(), "{:?}", one.stale_dimensions);

    // The block's top edge at 1:2, as a_dimension_is_drawn_after_the_views_on_the_sheet has it: 10 above it.
    let tips: Vec<f64> = group_of(&one.scene, id)
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Fill { region } => Some(region.outer.segs[0].start().y),
            _ => None,
        })
        .collect();
    assert!(tips.iter().all(|y| (y - 165.0).abs() < 1e-9), "{tips:?}");

    let end = settled(&mut s, sheet);
    let projections = s.drawing_scenes.projections;
    run(&mut s, "drawing.dimension.edit", json!({"dimension": ids::encode(id), "set": {"offset_mm": 20.0}}));
    let edited = settled(&mut s, sheet);
    assert_eq!(s.drawing_scenes.projections, projections);
    assert_eq!(bytes_of(group_of(&edited.scene, front)), bytes_of(group_of(&end.scene, front)));
    assert_ne!(bytes_of(group_of(&edited.scene, id)), bytes_of(group_of(&end.scene, id)));
}

/// The nearest stroke to a point: on a line, on a whole circle from outside and inside, none past
/// the band or a line's end, the one painted last when two are as near, and a picture passed over.
#[test]
fn a_point_finds_the_nearest_stroke_within_the_band() {
    let stroke = |seg: Seg2| Item::Stroke { path: vec![seg], closed: false, width_mm: 0.5, pattern: None };
    let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU };
    let line = Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) };
    let picture =
        Item::Picture(Picture { source: 0, rect: Aabb2 { min: Vec2::new(-20.0, -20.0), max: Vec2::new(20.0, 20.0) }, opacity: 1.0, clip: None });
    let items = [picture, stroke(circle), stroke(line), stroke(line)];
    let near = |x: f64, y: f64, band: f64| nearest_stroke(&items, Vec2::new(x, y), band);
    let close = |got: Option<(usize, f64)>, at: usize, distance: f64| got.is_some_and(|(a, d)| a == at && (d - distance).abs() < 1e-6);
    assert!(close(near(5.25, 0.0, 0.5), 1, 0.25), "outside the circle");
    assert!(close(near(0.0, 4.5, 0.5), 1, 0.5), "inside it, at the band");
    assert_eq!(near(0.0, 0.0, 0.5), None, "its centre is 5 mm from it, and the picture is no line");
    assert!(close(near(9.5, 5.0, 1.0), 3, 0.5), "the second of two as near");
    assert_eq!(near(10.0, 10.75, 0.5), None, "past a line's end");
    assert!(close(near(10.0, 10.0, 0.0), 3, 0.0), "on it, with no band");
    assert_eq!(near(f64::NAN, 0.0, 1.0), None);
}

/// The left of two equally close lines is painted last. A decoration on the pointer has no
/// model owner. Changing the pick band, or moving to a curved or multi-piece stroke, reuses
/// the same index and must give exactly the result of the original scan.
#[test]
fn indexed_line_picks_match_a_scan_and_skip_distant_strokes() {
    let stroke = |path| Item::Stroke { path, closed: false, width_mm: 0.5, pattern: None };
    let vertical = |x| stroke(vec![Seg2::Line { a: Vec2::new(x, -2.0), b: Vec2::new(x, 2.0) }]);
    let mut items: Vec<_> = (0..1024).map(|i| vertical(f64::from(1023 - 2 * i))).collect();
    items.push(vertical(0.0));
    items.push(stroke(vec![Seg2::Arc { center: Vec2::new(0.0, 20.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU }]));
    items.push(stroke(vec![
        Seg2::Line { a: Vec2::new(-5.0, 30.0), b: Vec2::new(0.0, 35.0) },
        Seg2::Line { a: Vec2::new(0.0, 35.0), b: Vec2::new(5.0, 30.0) },
    ]));
    let mut sources = vec![Some((0, Source::Edge { edge: 0, tangent: false })); items.len()];
    sources[1024] = None;
    let owners = Owners { picture: None, bodies: Vec::new(), items: sources, covered_edges: Vec::new(), picks: Default::default() };
    assert_eq!(owners.nearest(&items, Vec2::ZERO, 1.0), Some((512, 1.0)));
    assert_eq!(owners.nearest(&items, Vec2::ZERO, 1.0_f64.next_down()), None);
    let mut candidates = 0;
    owners.pick_runs(&items, Vec2::ZERO, 1.0, |_, count| candidates += count);
    assert!(candidates < 64, "a local pick visited {candidates} of {} strokes", items.len());
    for i in -32..=32 {
        let x = f64::from(i) * 0.25;
        for y in [0.0, 2.25, 15.0, 20.0, 32.5] {
            let p = Vec2::new(x, y);
            for band in [0.0, 0.25, 1.0, 5.0] {
                let scan = nearest_indexed_stroke(items.iter().enumerate().filter(|(at, _)| *at != 1024), p, band);
                assert_eq!(owners.nearest(&items, p, band), scan, "point {p:?}, band {band}");
            }
        }
    }
}

#[test]
fn hidden_picks_share_the_index_and_preserve_scan_ties_and_gaps() {
    let stroke = |x, dashed: bool| Item::Stroke {
        path: vec![Seg2::Line { a: Vec2::new(x, -2.0), b: Vec2::new(x, 2.0) }],
        closed: false,
        width_mm: 0.25,
        pattern: dashed.then(|| Dashes { lengths_mm: vec![1.0, 2.0], phase_mm: 0.0 }),
    };
    let mut items: Vec<_> = (0..2048).map(|i| stroke(f64::from(i) + 100., true)).collect();
    items[0] = stroke(1.0, true);
    items[3] = stroke(0.0, false);
    items[137] = stroke(-1.0, true);
    items[2047] = stroke(0.0, true);
    let mut sources = vec![Some((0, Source::Edge { edge: 0, tangent: false })); items.len()];
    sources[2047] = None;
    let owners = Owners { picture: None, bodies: Vec::new(), items: sources, covered_edges: Vec::new(), picks: Default::default() };
    let dashed = |item: &Item| matches!(item, Item::Stroke { pattern: Some(_), .. });
    let visited = std::cell::Cell::new(0);
    let hidden = owners.nearest_matching(&items, Vec2::ZERO, 1.0, |item| {
        visited.set(visited.get() + 1);
        dashed(item)
    });
    assert_eq!(hidden, Some((137, 1.0)));
    assert!(visited.get() < 64);
    assert_eq!(owners.nearest(&items, Vec2::ZERO, 1.0), Some((3, 0.0)));
    for point in [Vec2::ZERO, Vec2::new(0.25, 0.0), Vec2::new(100.5, 0.0)] {
        for band in [0.0, 0.5, 1.0_f64.next_down(), 1.0, 5.0] {
            let scan = items.iter().enumerate().filter(|(i, item)| owners.items[*i].is_some() && dashed(item));
            assert_eq!(owners.nearest_matching(&items, point, band, dashed), nearest_indexed_stroke(scan, point, band));
        }
    }
}

#[test]
fn indexed_line_picks_filter_each_run_and_include_the_last_partial_run() {
    let stroke =
        |x| Item::Stroke { path: vec![Seg2::Line { a: Vec2::new(x, -1.0), b: Vec2::new(x, 1.0) }], closed: false, width_mm: 0.5, pattern: None };
    let mut items = vec![Item::Stroke { path: Vec::new(), closed: false, width_mm: 0.5, pattern: None }; 32_769];
    let mut sources = vec![None; items.len()];
    // The first two strokes share one box. Only the second can be picked.
    items[0] = stroke(0.0);
    items[1] = stroke(1.0);
    items[32_768] = stroke(-1.0);
    sources[1] = Some((0, Source::Edge { edge: 0, tangent: false }));
    sources[32_768] = Some((0, Source::Edge { edge: 1, tangent: false }));
    let owners = Owners { picture: None, bodies: Vec::new(), items: sources, covered_edges: Vec::new(), picks: Default::default() };
    assert_eq!(owners.nearest(&items, Vec2::ZERO, 1.0), Some((32_768, 1.0)));
    assert_eq!(owners.nearest(&items, Vec2::ZERO, 0.1), None);
    assert_eq!(owners.nearest(&items, Vec2::new(1.0, 0.0), 0.0), Some((1, 0.0)));
}

/// A hover and a click share the index of what the view shows. A move changes only the
/// centre, but redrawing at another scale must retire the old boxes.
#[test]
fn indexed_line_picks_follow_a_move_and_a_redraw() {
    let (mut s, sheet, [front, _]) = front_and_top();
    settled(&mut s, sheet);
    // Repeat the block's strokes in place to exercise the indexed path on a small model.
    let drawn = &mut s.drawing_scenes.views.get_mut(&front).unwrap().drawn;
    let group = Arc::make_mut(drawn.group.as_mut().unwrap());
    let old = drawn.owners.as_ref().unwrap();
    let mut items = old.items.clone();
    for _ in 0..8 {
        group.items.extend_from_within(..);
        items.extend_from_within(..);
    }
    let owners = Arc::new(Owners { picture: None, bodies: old.bodies.clone(), items, covered_edges: Vec::new(), picks: Default::default() });
    drawn.owners = Some(owners.clone());
    let right = Vec2::new(175.0, 150.0);
    let hover = line_shown_at(&mut s, sheet, right, 0.1).unwrap().unwrap();
    assert!(owners.picks.get().is_some_and(Option::is_some));
    assert_eq!(line_at(&mut s, sheet, right, 0.1).unwrap(), Some(hover.clone()));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [160.0, 150.0]}}}));
    assert_eq!(line_shown_at(&mut s, sheet, right, 0.1).unwrap(), None);
    let moved = line_shown_at(&mut s, sheet, Vec2::new(185.0, 150.0), 0.1).unwrap().unwrap();
    assert_eq!(moved.source, hover.source);
    assert!(Arc::ptr_eq(&owners, s.drawing_scenes.views[&front].drawn.owners.as_ref().unwrap()));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:4"}}));
    assert!(line_at(&mut s, sheet, Vec2::new(172.5, 150.0), 0.1).unwrap().is_some());
    assert!(!Arc::ptr_eq(&owners, s.drawing_scenes.views[&front].drawn.owners.as_ref().unwrap()));
}

fn line_under(s: &mut Session, sheet: u64, point: [f64; 2], band: f64) -> Value {
    let reply = run(s, "drawing.scene.line", json!({"sheet": ids::encode(sheet), "point_mm": point, "band_mm": band}));
    let schema = output_schema_for::<crate::schema::drawing_scene::SheetLineResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply["line"].clone()
}

/// The front view at 1:2 fills 125..175 x 145..155 round (150, 150): a press near its top edge names
/// the edge, 0.2 mm away; one in its middle is 5 mm from any line; a moved view takes its lines along
/// and draws nothing; a view that can't be drawn has no lines. Nothing is evaluated, or changed.
#[test]
fn a_press_names_the_line_under_it() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let evaluations = s.evaluations;
    let doc = s.doc.clone();
    let line = line_under(&mut s, sheet, [150.0, 155.2], 0.5);
    assert_eq!(
        (&line["view"], &line["body"], &line["occurrence"], &line["reference"]),
        (&json!(ids::encode(front)), &json!("Block"), &json!([]), &json!(false)),
        "{line}"
    );
    assert_eq!(line["source"]["kind"], "edge", "{line}");
    assert!((line["distance_mm"].as_f64().unwrap() - 0.2).abs() < 1e-6, "{line}");
    assert_eq!(line_under(&mut s, sheet, [150.0, 150.0], 0.5), Value::Null);
    let wide = line_under(&mut s, sheet, [150.0, 150.0], 6.0);
    assert!((wide["distance_mm"].as_f64().unwrap() - 5.0).abs() < 1e-6, "{wide}");
    assert_eq!(line_under(&mut s, sheet, [10.0, 10.0], 1.0), Value::Null);
    let default_band = run(&mut s, "drawing.scene.line", json!({"sheet": ids::encode(sheet), "point_mm": [150.0, 155.9]}));
    assert_eq!(default_band["line"]["view"], json!(ids::encode(front)), "1 mm by default: {default_band}");
    assert_eq!(s.evaluations, evaluations);
    assert!(Arc::ptr_eq(&doc, &s.doc));

    let projections = s.drawing_scenes.projections;
    line_under(&mut s, sheet, [150.0, 155.2], 0.5);
    assert_eq!(s.drawing_scenes.projections, projections, "a press draws nothing");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [160.0, 150.0]}}}));
    assert_eq!(line_under(&mut s, sheet, [160.0, 155.2], 0.5)["view"], json!(ids::encode(front)));
    assert_eq!(s.drawing_scenes.projections, projections, "nor does a move");

    not_drawable_yet(&mut s, top);
    assert_eq!(line_under(&mut s, sheet, [160.0, 220.0], 40.0), Value::Null);
    for band in [json!(-1.0), json!("wide"), Value::Null] {
        assert!(s.execute("drawing.scene.line", &json!({"sheet": ids::encode(sheet), "point_mm": [0.0, 0.0], "band_mm": band})).is_err(), "{band}");
    }
    assert!(s.execute("drawing.scene.line", &json!({"sheet": "no such", "point_mm": [0.0, 0.0]})).is_err());
}

/// Two separate cylinders have the same rim in front projection. Even well away
/// from a seam, picking the omitted circle should name the back cylinder's edge.
#[test]
fn hidden_dimension_priority_picks_the_covered_circle_in_each_quadrant() {
    let mut s = Session::default();
    for (body, y) in [("FrontPin", 0), ("BackPin", 20)] {
        run(&mut s, "solid.cylinder", json!({"radius":10,"height":5,"base":[0,y,0],"axis":"Y","body_name":body,"operation":"new"}));
    }
    run(&mut s, "drawing.create", json!({}));
    let front = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [100, 160], "visual_style": "visible_hidden"});
    run(&mut s, "drawing.view.base", front);
    let sheet = s.doc.drawings[0].sheets[0].id;
    for point in [[106.0, 168.0], [94.0, 168.0], [94.0, 152.0], [106.0, 152.0]] {
        let ordinary = line_under(&mut s, sheet, point, 0.1);
        assert_eq!(ordinary["body"], "FrontPin", "{point:?}: {ordinary}");
        let p = json!({"sheet": "Sheet 1", "point_mm": point, "band_mm": 0.1, "prefer_hidden": true});
        let hit = run(&mut s, "drawing.scene.line", p);
        assert_eq!(hit["line"]["body"], "BackPin", "{point:?}: {hit}");
        assert_eq!(hit["line"]["source"]["kind"], "edge");
        assert_eq!(line_under(&mut s, sheet, point, 0.1), ordinary);
    }
}

/// A 45 mm cover hides the plate's top edge. A 6 mm notch at x=30 leaves
/// 100 - (30 + 6) = 64 mm of that edge to the right, including the covered part.
#[test]
fn hidden_dimension_priority_names_the_model_edge_under_a_cover() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Plate"}));
    let notch = json!({"radius": 6, "height": 52, "base": [30, -1, 20], "axis": "Y", "operation": "cut", "targets": ["Plate"]});
    run(&mut s, "solid.cylinder", notch);
    let cover = json!({"corner": [15, -10, 0], "length": 45, "width": 5, "height": 20, "body_name": "Cover", "operation": "new"});
    run(&mut s, "solid.box", cover);
    run(&mut s, "drawing.create", json!({}));
    let front = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [100, 160], "visual_style": "visible_hidden"});
    let view = run(&mut s, "drawing.view.base", front)["view"].clone();
    let sheet = s.doc.drawings[0].sheets[0].id;
    let pick = |s: &mut Session, point: [f64; 2], prefer: bool| {
        let p = json!({"sheet": "Sheet 1", "point_mm": point, "band_mm": 0.15, "prefer_hidden": prefer});
        run(s, "drawing.scene.line", p)["line"].clone()
    };
    let on = [100.0, 170.0];
    let visible = line_under(&mut s, sheet, on, 0.15);
    let projections = s.drawing_scenes.projections;
    assert_eq!(visible["body"], "Cover");
    assert_eq!(pick(&mut s, on, false), visible);
    let hidden = pick(&mut s, on, true);
    assert_eq!(hidden["body"], "Plate");
    // The same model edge is visible beyond the cover. Its rear rim must not take its place.
    let exposed = [130.0, 170.0];
    assert_eq!(hidden["source"], line_under(&mut s, sheet, exposed, 0.15)["source"]);
    assert_eq!(pick(&mut s, exposed, true), pick(&mut s, exposed, false));
    // Just inside the rim, a dashed arc is in the band but the cover is nearer.
    let near = [85.9, 170.0];
    assert_eq!(pick(&mut s, near, false)["body"], "Cover");
    let arc = pick(&mut s, near, true);
    assert_eq!(arc["body"], "Plate");
    assert_eq!(arc["source"], line_under(&mut s, sheet, [80.0, 164.0], 0.15)["source"]);
    assert_eq!(s.drawing_scenes.projections, projections, "picking must not redraw the view");
    for (hit, expected) in [(&visible, 45.0), (&hidden, 64.0)] {
        let edge = json!({"body": hit["body"], "index": hit["source"]["edge"]});
        let p = json!({"view": view, "kind": {"length": {"edge": edge}}});
        let dimension = run(&mut s, "drawing.dimension.add", p);
        assert_eq!(dimension["exact"], true);
        assert!((dimension["value"].as_f64().unwrap() - expected).abs() < 1e-6, "{dimension}");
    }
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"visual_style": "visible"}}));
    assert_eq!(pick(&mut s, on, true)["body"], "Cover");
    assert!(pick(&mut s, [80.0, 164.0], true).is_null());
}

/// A press names the part a line is of, and says when that part is reference: part `over`'s top edge
/// lies at z 20 and x 10..30, drawn with the percent taking it in.
#[test]
fn a_press_names_the_part_and_its_role() {
    let (design, over) = under_and_over();
    let (mut s, sheet, [front, _]) = front_and_top_of(design);
    // The two parts span x 0..30 and z 0..20, round (150, 150) at 1:2: the edge at y 155.
    let line = line_under(&mut s, sheet, [152.0, 155.1], 0.5);
    assert_eq!((&line["occurrence"], &line["reference"], &line["body"]), (&json!([over]), &json!(false), &json!("BodyOver")), "{line}");
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "occurrence.bom_type", json!({"occurrence": over, "bom_type": "reference"}));
    run(&mut s, "drawing.open", drawing);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"reference_shown_percent": 100}}));
    // The extents are now the part under it, x 0..20 and z 0..10, so z 20 is at y 157.5.
    let line = line_under(&mut s, sheet, [155.0, 157.6], 0.5);
    assert_eq!((&line["occurrence"], &line["reference"]), (&json!([over]), &json!(true)), "{line}");
}

/// A press names what drew a line, on each placement of a part placed twice: a round bar of radius
/// 10 and height 20 along Z, the second 40 along X. Its outline is the bar's silhouette, by the face
/// it lies on, and its top is an edge, each through the occurrence pressed. At 1:2 round (150, 150)
/// the two span x -10..50 and z 0..20: the far sides at x 135 and 165, the tops at y 155.
#[test]
fn a_press_names_what_drew_the_line_on_each_placement() {
    let mut design = Session::default();
    let first = run(&mut design, "component.create", json!({"name": "Bar"}))["occurrence"].as_u64().unwrap();
    run(&mut design, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Round", "operation": "new"}));
    run(&mut design, "component.activate", json!({"component": 0}));
    let second = run(&mut design, "occurrence.copy", json!({"component": "Bar", "translate": [40, 0, 0]}))["occurrence"].as_u64().unwrap();
    let (mut s, sheet, _) = front_and_top_of(design);
    let side = |s: &Session, x: f64| {
        let state = s.model.state();
        let body = state.body("Round").unwrap();
        solidcraft_doc::appearance::face_index_at(body, cad_values::Vec3::new(x, 0.0, 10.0)).unwrap()
    };
    let (left, right) = (side(&s, -10.0), side(&s, 10.0));
    for (x, occurrence, face) in [(135.1, first, left), (164.9, second, right)] {
        let line = line_under(&mut s, sheet, [x, 150.0], 0.5);
        assert_eq!((&line["body"], &line["occurrence"]), (&json!("Round"), &json!([occurrence])), "{line}");
        assert_eq!((&line["source"]["kind"], &line["source"]["face"]), (&json!("silhouette"), &json!(face)), "{line}");
    }
    let edges = {
        let state = s.model.state();
        state.body("Round").unwrap().mesh().edges.clone()
    };
    for (x, occurrence) in [(140.0, first), (160.0, second)] {
        let line = line_under(&mut s, sheet, [x, 155.1], 0.5);
        assert_eq!((&line["occurrence"], &line["source"]["kind"]), (&json!([occurrence]), &json!("edge")), "{line}");
        let edge = edges.get(line["source"]["edge"].as_u64().unwrap() as usize).unwrap();
        assert!(edge.iter().all(|p| (p.z - 20.0).abs() < 1e-9), "the top rim: {line}");
    }
}

/// A view's pictures come before its strokes in its group: with `Over` as a shaded reference part over
/// `Under`'s visible lines, a press on `Under`'s top edge (z 10, at y 152.5) still names `Under`, and
/// the same edge as with `Over` left out, which has no picture.
#[test]
fn a_press_lines_up_with_the_strokes_behind_a_views_pictures() {
    let (design, over) = under_and_over();
    let (mut s, sheet, [front, _]) = front_and_top_of(design);
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "occurrence.bom_type", json!({"occurrence": over, "bom_type": "reference"}));
    run(&mut s, "drawing.open", drawing);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"reference_style": "shaded", "reference_shown_percent": 100}}));
    let scene = built(&s, sheet).scene;
    let items = &scene.groups.iter().find(|g| g.object == front).unwrap().items;
    assert!(matches!(items.first(), Some(Item::Picture(_))), "the shaded part's picture comes first");
    let line = line_under(&mut s, sheet, [148.0, 152.6], 0.5);
    assert_eq!((&line["body"], &line["reference"]), (&json!("BodyUnder"), &json!(false)), "{line}");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"hide": [[over]]}}));
    let alone = line_under(&mut s, sheet, [148.0, 152.6], 0.5);
    assert_eq!((&alone["body"], &alone["source"]), (&line["body"], &line["source"]), "{line} {alone}");
}

/// A view the sheet leaves out, its lines past a paper scene's records, has no line to press, though
/// its own lines run under the point: the page doesn't show them.
#[test]
fn a_press_on_a_view_the_sheet_leaves_out_names_no_line() {
    let (mut s, sheet, [front, _]) = front_and_top();
    assert_eq!(line_under(&mut s, sheet, [150.0, 155.2], 0.5)["view"], json!(ids::encode(front)));
    // Too many records, with the place, frame and owners the view was drawn with.
    let real = overfill(&mut s, front);
    let drawn = &mut s.drawing_scenes.views.get_mut(&front).unwrap().drawn;
    (drawn.boundary, drawn.frame, drawn.owners) = (real.boundary, real.frame, real.owners);
    assert_eq!(line_under(&mut s, sheet, [150.0, 150.0], 0.5), Value::Null);
    let status = extract(&mut s, sheet).unwrap().views.into_iter().find(|v| v.view == front).map(|v| v.status);
    assert!(matches!(status, Some(Status::Failed(_))), "{status:?}");
}

/// In every style, a view's boundary among the scene's objects is the one inspect says, reference
/// parts and percent included, whether or not the view can be drawn yet (E7a).
#[test]
fn a_views_boundary_in_the_scene_is_its_boundary_in_every_style() {
    let (design, over) = under_and_over();
    let (mut s, sheet, [front, _]) = front_and_top_of(design);
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "occurrence.bom_type", json!({"occurrence": over, "bom_type": "reference"}));
    run(&mut s, "drawing.open", drawing);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"reference_shown_percent": 50}}));
    for style in ["visible", "visible_hidden", "shaded", "shaded_visible", "shaded_visible_hidden"] {
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": style}}));
        let inspected = run(&mut s, "drawing.view.inspect", json!({"view": ids::encode(front)}));
        let corner = |at: &str| Vec2::new(inspected["boundary_mm"][at][0].as_f64().unwrap(), inspected["boundary_mm"][at][1].as_f64().unwrap());
        let objects = built(&s, sheet).objects;
        let boundary = objects.iter().find(|o| o.object == front).and_then(|o| o.boundary_mm).unwrap();
        assert!((boundary.min - corner("min")).len() < 1e-9 && (boundary.max - corner("max")).len() < 1e-9, "{style}: {boundary:?} {inspected}");
    }
}

/// What a dropped result must leave as it was: the provider's scene and its number, the design,
/// its undo and redo steps, the session's revision and whether it needs saving.
fn untouched(s: &mut Session, sheet: u64) -> (String, u64, String, [usize; 2], u64, bool) {
    let shown = extract(s, sheet).unwrap();
    (bytes(&shown.scene), shown.generation, s.doc.to_json(), [s.undo.len(), s.redo.len()], s.revision, s.is_dirty())
}

/// The block with a 10 mm cube on it, in a component of its own, and [`front_and_top`]'s drawing of
/// them, open: the session, the sheet and the cube's occurrence.
fn cube_on_block() -> (Session, u64, Value) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    let cube = run(&mut s, "component.create", json!({"name": "Cube", "grounded": false}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 20]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (s, sheet, _) = front_and_top_of(s);
    (s, sheet, cube)
}

fn two_live_drawing_pages() -> (Session, [(u64, u64); 2]) {
    let (s, first_sheet, _) = front_and_top();
    let first = s.open_drawing.unwrap();
    let (mut s, second_sheet, [second_front, _]) = front_and_top_of(s);
    let second = s.open_drawing.unwrap();
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(second_front),"set":{"scale":"1:4"}}));
    let context = crate::ViewContext::new(
        vec![
            crate::ViewDescriptor { id: 1, kind: solidcraft_views::ViewKind::Model, window: 0, subject: None },
            crate::ViewDescriptor {
                id: 2,
                kind: solidcraft_views::ViewKind::Sheet,
                window: 0,
                subject: Some(format!("{}/{}", ids::encode(first), ids::encode(first_sheet))),
            },
            crate::ViewDescriptor {
                id: 3,
                kind: solidcraft_views::ViewKind::Sheet,
                window: 1,
                subject: Some(format!("{}/{}", ids::encode(second), ids::encode(second_sheet))),
            },
        ],
        2,
        vec![2, 3, 1],
    )
    .unwrap();
    s.set_view_context(context).unwrap();
    (s, [(first, first_sheet), (second, second_sheet)])
}

#[test]
fn jobs_for_two_live_drawings_finish_in_their_own_caches_after_other_pages_paint() {
    let (mut s, pages) = two_live_drawing_pages();
    let original = (s.doc.to_json(), s.undo.len(), s.revision);
    for _ in 0..4 {
        for (index, (drawing, sheet)) in pages.iter().copied().enumerate() {
            s.open_drawing = Some(drawing);
            extract(&mut s, sheet).unwrap();
            if let Some(job) = begin(&mut s) {
                let (other, other_sheet) = pages[1 - index];
                s.open_drawing = Some(other);
                extract(&mut s, other_sheet).unwrap();
                assert!(finish(&mut s, job.run()), "painting another drawing preserves this request");
                assert_eq!(s.open_drawing, Some(other), "worker acceptance restores the focused receiver");
            }
        }
    }
    for (drawing, sheet) in pages {
        s.open_drawing = Some(drawing);
        let shown = extract(&mut s, sheet).unwrap();
        assert!(shown.stale.is_empty());
        assert_eq!(bytes(&shown.scene), bytes(&built(&s, sheet).scene));
        assert!(begin(&mut s).is_none());
        assert_eq!(s.drawing_scenes.projections, 2, "each drawing's two views complete once");
        assert!(s.drawing_scenes.parked.values().all(|cache| cache.parked.is_empty()));
    }
    assert_eq!((s.doc.to_json(), s.undo.len(), s.revision), original);
}

#[test]
fn parallel_drawing_requests_keep_cancellation_and_latest_request_scoped_to_their_drawing() {
    let (mut s, [(first, first_sheet), (second, second_sheet)]) = two_live_drawing_pages();
    s.open_drawing = Some(first);
    extract(&mut s, first_sheet).unwrap();
    let cancelled = begin(&mut s).unwrap().run();
    s.open_drawing = Some(second);
    extract(&mut s, second_sheet).unwrap();
    let second_done = begin(&mut s).unwrap().run();
    s.open_drawing = Some(first);
    cancel(&mut s);
    assert!(finish(&mut s, second_done), "cancelling one drawing preserves another's independent request");
    assert_eq!(s.open_drawing, Some(first));
    assert!(!finish(&mut s, cancelled));
    let earlier = begin(&mut s).unwrap().run();
    let latest = begin(&mut s).unwrap().run();
    s.open_drawing = Some(second);
    extract(&mut s, second_sheet).unwrap();
    assert!(!finish(&mut s, earlier));
    assert!(finish(&mut s, latest));
    assert_eq!(s.open_drawing, Some(second));
    s.open_drawing = Some(first);
    extract(&mut s, first_sheet).unwrap();
    let stale = begin(&mut s).unwrap().run();
    s.open_drawing = Some(second);
    run(&mut s, "drawing.set", json!({"name":"Changed during the worker"}));
    assert!(!finish(&mut s, stale), "parked results retain the existing source-revision guard");
    assert_eq!(s.open_drawing, Some(second));
}

#[test]
fn closed_drawing_tiles_release_live_requests_and_parked_exports_use_their_own_lines() {
    let (mut s, [(first, first_sheet), (second, second_sheet)]) = two_live_drawing_pages();
    for (drawing, sheet) in [(first, first_sheet), (second, second_sheet)] {
        s.open_drawing = Some(drawing);
        extract(&mut s, sheet).unwrap();
        while let Some(job) = begin(&mut s) {
            assert!(finish(&mut s, job.run()));
        }
    }
    s.open_drawing = Some(first);
    let copied = s.scratch_as_shown();
    let view = s.doc.drawing(first).unwrap().views[0].id;
    assert_eq!(copied.drawing_scenes.views.get(&view).unwrap().view.view, s.doc.drawing(first).unwrap().resolve_view(view).unwrap());
    assert!(copied.drawing_scenes.parked.is_empty());
    extract(&mut s, first_sheet).unwrap();
    // A changed view supplies a fresh request without changing its owning tile.
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(view),"set":{"scale":"1:3"}}));
    extract(&mut s, first_sheet).unwrap();
    let retired = begin(&mut s).unwrap().run();
    s.open_drawing = Some(second);
    extract(&mut s, second_sheet).unwrap();
    let context = crate::ViewContext::new(
        vec![crate::ViewDescriptor {
            id: 3,
            kind: solidcraft_views::ViewKind::Sheet,
            window: 1,
            subject: Some(format!("{}/{}", ids::encode(second), ids::encode(second_sheet))),
        }],
        3,
        vec![3],
    )
    .unwrap();
    s.set_view_context(context).unwrap();
    assert!(!finish(&mut s, retired));
    assert!(!s.drawing_scenes.parked.contains_key(&first));
    assert!(s.drawing_scenes.kept.of(first).is_some(), "closed tiles retain the existing last-line fallback without world states");
}

/// Lines worked out beside the window (#4892 B7) on another thread are taken once they come back,
/// a view at a time, until the provider's scene is the built one, byte for byte; then nothing is
/// asked for. Taking them changes nothing authored and adds no undo step.
#[test]
fn a_job_beside_the_window_draws_as_a_step_does() {
    let (mut s, sheet, _) = front_and_top();
    extract(&mut s, sheet).unwrap();
    let (doc, undo, revision) = (s.doc.to_json(), s.undo.len(), s.revision);
    while let Some(job) = begin(&mut s) {
        let done = std::thread::spawn(move || job.run()).join().unwrap();
        assert!(finish(&mut s, done));
    }
    let end = extract(&mut s, sheet).unwrap();
    assert_eq!((end.stale.len(), bytes(&end.scene), s.drawing_scenes.projections), (0, bytes(&built(&s, sheet).scene), 2));
    assert_eq!((s.doc.to_json(), s.undo.len(), s.revision), (doc, undo, revision));
}

/// The jobs for every view that can be drawn at the same time as the first one waiting.
fn begin_together(s: &mut Session) -> Vec<Job> {
    let first = begin(s).unwrap();
    std::iter::once(first).chain(std::iter::from_fn(|| begin_beside(s))).collect()
}

/// `jobs`, each on a thread of its own, all at the same time.
fn run_together(jobs: Vec<Job>) -> Vec<Done> {
    let workers: Vec<_> = jobs.into_iter().map(|job| std::thread::spawn(move || job.run())).collect();
    workers.into_iter().map(|worker| worker.join().unwrap()).collect()
}

/// Views drawn at the same time (#43319) end at the built sheet, byte for byte, whichever is finished
/// first, and prepare each body once between them. The ordinate set stands 55 above the front view,
/// where the top view is drawn: laid out before the page knows the top view's box, it is read again
/// to keep off it.
#[test]
fn views_drawn_at_the_same_time_end_at_the_built_sheet_in_any_order() {
    for last_first in [false, true] {
        let (mut s, sheet, [front, _]) = front_and_top();
        let kind = json!({"ordinate": {"origin": [0, 0, 20], "targets": [[100, 0, 20]], "direction": "horizontal"}});
        run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": kind, "offset_mm": 55}));
        s.drawing_scenes = Cache::default();
        extract(&mut s, sheet).unwrap();
        let jobs = begin_together(&mut s);
        assert_eq!(jobs.len(), 2, "both views at once");
        let mut done = run_together(jobs);
        if last_first {
            done.reverse();
        }
        for done in done {
            assert!(finish(&mut s, done));
        }
        let end = settled(&mut s, sheet);
        assert_eq!(bytes(&end.scene), bytes(&built(&s, sheet).scene), "last first: {last_first}");
        assert_eq!(s.drawing_scenes.projections, 2, "neither view is drawn again");
        assert_eq!(end.views.iter().filter_map(|view| view.stats).map(|stats| stats.prepared).sum::<usize>(), 1, "the block, once");
        assert!(s.drawing_scenes.prepared.as_ref().is_some_and(|prepared| !prepared.holds_meshes()), "the meshes go once no view waits");
    }
}

/// The window starts a view while another prepares its bodies without waiting for it: a wait here
/// would hang the test.
#[test]
fn starting_a_view_beside_another_never_waits_for_it() {
    let (mut s, sheet, _) = front_and_top();
    extract(&mut s, sheet).unwrap();
    let first = begin(&mut s).unwrap();
    let prepared = s.drawing_scenes.prepared.clone().unwrap();
    assert!(prepared.while_preparing(|| begin_beside(&mut s)).is_some());
    drop(first);
}

/// A model change drops every view being drawn, and no view of the new model starts beside one of the
/// old. The sheet then ends at the new model's, with the bodies prepared for the old one carried over.
#[test]
fn a_model_change_drops_every_view_drawn_at_the_same_time() {
    let (mut s, sheet, _) = front_and_top();
    extract(&mut s, sheet).unwrap();
    let jobs = begin_together(&mut s);
    assert_eq!(jobs.len(), 2);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 40, "corner": [0, 0, 0], "body_name": "Post", "operation": "new"}));
    extract(&mut s, sheet).unwrap();
    assert!(begin_beside(&mut s).is_none(), "nothing starts beside views of the old model");
    for done in run_together(jobs) {
        assert!(!finish(&mut s, done));
    }
    let jobs = begin_together(&mut s);
    assert_eq!(jobs.len(), 2);
    for done in run_together(jobs) {
        assert!(finish(&mut s, done));
    }
    let end = settled(&mut s, sheet);
    assert_eq!(bytes(&end.scene), bytes(&built(&s, sheet).scene));
    assert_eq!(end.views.iter().filter_map(|view| view.stats).map(|stats| stats.prepared).sum::<usize>(), 1, "the post alone");
}

/// What makes bodies of its own, a section, isn't started beside other views, nor is one of two views
/// that look the same way, a view and its detail, beside the other: each waits for [`begin`]. Nothing
/// starts beside nothing. The views are drawn in the order of their ids, which differ in each run.
#[test]
fn a_section_and_a_detail_wait_for_their_turn() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let region = json!({"circle": {"centre": [50.0, 10.0], "radius": 6.0}});
    let made = run(&mut s, "drawing.view.detail", json!({"parent": ids::encode(front), "boundary": region, "place": {"at": [300.0, 200.0]}}));
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let section = add_full_section(&mut s, front, 50.0);
    s.drawing_scenes = Cache::default();
    extract(&mut s, sheet).unwrap();
    assert!(begin_beside(&mut s).is_none());
    let jobs = begin_together(&mut s);
    let views: Vec<u64> = jobs.iter().filter_map(Job::view).collect();
    assert!(views.contains(&top), "{views:?}");
    assert!(views.contains(&front) != views.contains(&detail), "one of the two: {views:?}");
    assert!(!views[1..].contains(&section), "{views:?}");
    for done in run_together(jobs) {
        assert!(finish(&mut s, done));
    }
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
    assert_eq!(s.drawing_scenes.projections, 4);
}

/// A sheet's views drawn beside the window prepare each body for exact lines once between them, as
/// a built sheet's do (#25781): the front view's job prepares the block and lends it to the top
/// view's, and each has `hlr` draw its own scene. Once no view waits the meshes go and the rest
/// stays: at another scale both views are drawn again with no body prepared and no scene drawn by
/// `hlr`. When the model gains a body, only that body is prepared: the block is carried to the new
/// model state, and each view has `hlr` draw its scene again, which now holds two bodies.
#[test]
fn views_drawn_beside_the_window_prepare_each_body_once() {
    let (mut s, sheet, [front, _]) = front_and_top();
    // Per view, the bodies it prepared and the scenes it had `hlr` draw.
    let drawn = |s: &mut Session| -> Vec<(usize, usize)> {
        extract(s, sheet).unwrap();
        while let Some(job) = begin(s) {
            assert!(finish(s, job.run()));
        }
        assert!(s.drawing_scenes.prepared.as_ref().is_some_and(|prepared| !prepared.holds_meshes()), "the meshes go once no view waits");
        extract(s, sheet).unwrap().views.iter().filter_map(|view| view.stats).map(|stats| (stats.prepared, stats.scenes)).collect()
    };
    assert_eq!(drawn(&mut s), [(1, 1), (0, 1)]);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
    assert_eq!(drawn(&mut s), [(0, 0), (0, 0)]);
    // A design change that moves no geometry gives the model a new state: its bodies are the same,
    // so what was prepared and what `hlr` drew are carried to it.
    let before = s.world_state().unwrap();
    run(&mut s, "component.create", json!({"name": "Spare"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    assert!(!Arc::ptr_eq(&before, &s.world_state().unwrap()), "the test needs a new model state");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:5"}}));
    assert_eq!(drawn(&mut s), [(0, 0), (0, 0)]);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "body_name": "Cube", "operation": "new"}));
    assert_eq!(drawn(&mut s), [(1, 1), (0, 1)]);
}

/// After a change to the design, a section view cuts and prepares again only the bodies the change
/// made anew: a body the change left as it was takes its earlier cut, the same cut body, so what was
/// prepared of it is kept. The cuts are the same as cutting every body again.
#[test]
fn a_section_view_prepares_again_only_the_bodies_a_change_made_anew() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": "w", "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "A", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [0, 30, 0], "body_name": "B", "operation": "new"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let section = add_full_section(&mut s, front, 10.0);
    // Per view, the bodies it prepared.
    let prepared = |s: &mut Session| -> std::collections::BTreeMap<u64, usize> {
        extract(s, sheet).unwrap();
        while let Some(job) = begin(s) {
            assert!(finish(s, job.run()));
        }
        extract(s, sheet).unwrap().views.iter().filter_map(|view| view.stats.map(|stats| (view.view, stats.prepared))).collect()
    };
    assert_eq!(prepared(&mut s)[&section], 2, "the section prepares both cut bodies once");
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "25 mm"}));
    assert_eq!(prepared(&mut s)[&section], 1, "only the box the change made anew is cut and prepared again");
    let d = s.drawing("test").unwrap().clone();
    assert_eq!(bytes(&as_shown(&mut s, &d, sheet).unwrap().scene), bytes(&built(&s, sheet).scene), "the same as cutting every body again");
}

/// A command that reads a sheet the window has drawn draws no view again (#25781): it takes each
/// view as its job drew it, and its scene is the built one, byte for byte. A view whose scale
/// changed since is drawn for the read, and kept, so the next read draws none.
#[test]
fn a_read_of_a_sheet_takes_the_views_the_window_drew() {
    let (mut s, sheet, [front, _]) = front_and_top();
    extract(&mut s, sheet).unwrap();
    while let Some(job) = begin(&mut s) {
        assert!(finish(&mut s, job.run()));
    }
    let d = s.drawing("test").unwrap().clone();
    let read = |s: &mut Session, d: &Drawing| {
        super::built_views::take();
        let scene = as_shown(s, d, sheet).unwrap();
        (bytes(&scene.scene), super::built_views::take())
    };
    let (taken, drawn) = read(&mut s, &d);
    assert_eq!(drawn, 0, "both views are the window's");
    assert_eq!(taken, bytes(&built(&s, sheet).scene));
    assert_eq!(super::built_views::take(), 2, "a build with no cache to read draws both");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
    let d = s.drawing("test").unwrap().clone();
    let (scaled, drawn) = read(&mut s, &d);
    assert_eq!((drawn, &scaled), (2, &bytes(&built(&s, sheet).scene)), "the top view follows its parent's scale");
    super::built_views::take();
    assert_eq!(read(&mut s, &d), (scaled.clone(), 0));
    // A view whose reason was replaced when it took a new model state is drawn again for the read:
    // what drawing it says besides is not in what was kept.
    s.drawing_scenes.views.get_mut(&front).unwrap().retold = true;
    assert_eq!(read(&mut s, &d), (scaled, 1));
}

fn projection_for_width(s: &Session, view: u64) -> Arc<WidthLines> {
    let (_, _, input) = s.drawing_scenes.widths.iter().find(|(id, ..)| *id == view).expect("a retained projection");
    input.clone()
}

/// Exercise projection reuse on a small block. The front view and its section
/// inherit a new width together. The hatch pattern and owners must be made anew.
#[test]
fn line_width_reuses_projection_but_rebuilds_hatching_and_owners() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let section = add_full_section(&mut s, front, 40.0);
    run(&mut s, "drawing.set", json!({"line_weights": {"visible": 0.6}}));
    s.drawing_scenes.width_min_bytes = Some(0);
    let before = settled(&mut s, sheet);
    // Matching scene bytes do not tell us whether the same strokes can still be picked.
    let picks = |s: &Session| {
        [front, section].map(|id| {
            let drawn = &s.drawing_scenes.views[&id].drawn;
            let owners = drawn.owners.as_ref().unwrap();
            let items = &drawn.group.as_ref().unwrap().items;
            let point = items
                .iter()
                .zip(&owners.items)
                .find_map(|(item, owner)| match item {
                    Item::Stroke { path, .. } if owner.is_some() => path.iter().find_map(|seg| match seg {
                        Seg2::Line { a, b } => Some((*a + *b) * 0.5),
                        _ => None,
                    }),
                    _ => None,
                })
                .unwrap();
            let (at, _) = owners.nearest(items, point, 0.1).unwrap();
            let (body, source) = owners.items[at].unwrap();
            (owners.bodies[body].clone(), source)
        })
    };
    let original_picks = picks(&s);
    let front_lines = projection_for_width(&s, front);
    let cut_lines = projection_for_width(&s, section);
    let original = s.drawing_scenes.views[&section].drawn.hatches[0].spacing_mm;
    let old_owners = s.drawing_scenes.views[&section].drawn.owners.clone().unwrap();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"line_group": "0.7"}}));
    let after = settled(&mut s, sheet);
    assert_ne!(bytes(&before.scene), bytes(&after.scene));
    assert_eq!(bytes(&after.scene), bytes(&built(&s, sheet).scene));
    // The new group changes the hatch spacing but keeps the visible layer's own pen.
    assert!(group_of(&after.scene, front).items.iter().any(|item| matches!(item, Item::Stroke { width_mm, .. } if *width_mm == 0.6)));
    let cut = &s.drawing_scenes.views[&section].drawn;
    assert_ne!(cut.hatches[0].spacing_mm, original);
    let owners = cut.owners.as_ref().unwrap();
    assert!(!Arc::ptr_eq(owners, &old_owners));
    assert_eq!(owners.items.len(), cut.group.as_ref().unwrap().items.len());
    assert_eq!(picks(&s), original_picks);
    for (id, old) in [(front, &front_lines), (section, &cut_lines)] {
        assert!(Arc::ptr_eq(old, &projection_for_width(&s, id)), "view {id} projected again");
        let stats = s.drawing_scenes.views[&id].drawn.stats.unwrap();
        assert_eq!((stats.prepared, stats.scenes, stats.prepare_ms, stats.projection_ms, stats.occlusion_ms), (0, 0, 0.0, 0.0, 0.0));
        assert_eq!(stats.bodies, old.lines.stats.bodies);
    }
    run(&mut s, "edit.undo", json!({}));
    let restored = settled(&mut s, sheet);
    assert_eq!(bytes(&restored.scene), bytes(&before.scene));
    assert_eq!(picks(&s), original_picks);
    assert_eq!(s.drawing_scenes.views[&section].drawn.hatches[0].spacing_mm, original);
    assert!(Arc::ptr_eq(&front_lines, &projection_for_width(&s, front)));
    assert!(Arc::ptr_eq(&cut_lines, &projection_for_width(&s, section)));
}

#[test]
fn line_width_rejects_a_different_scale_world_or_measured_cut() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let section = add_full_section(&mut s, front, 40.0);
    s.drawing_scenes.width_min_bytes = Some(0);
    settled(&mut s, sheet);
    let first = projection_for_width(&s, front);
    let cut = projection_for_width(&s, section);
    // The old numbered cut is no longer held. Even an identical cut made again must project again.
    s.drawing_scenes.section_prepared = SectionCaches::default();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"line_group": "0.7"}}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
    assert!(Arc::ptr_eq(&first, &projection_for_width(&s, front)));
    assert!(!Arc::ptr_eq(&cut, &projection_for_width(&s, section)));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"line_group": "0.35", "scale": "1:4"}}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
    let scaled = projection_for_width(&s, front);
    assert!(!Arc::ptr_eq(&first, &scaled));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [120, 0, 0], "operation": "new"}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"line_group": "0.7"}}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
    assert!(!Arc::ptr_eq(&scaled, &projection_for_width(&s, front)));
}

#[test]
fn line_width_jobs_can_finish_in_reverse_order() {
    let (mut s, sheet, views) = front_and_top();
    s.drawing_scenes.width_min_bytes = Some(0);
    let before = settled(&mut s, sheet);
    let inputs = views.map(|id| projection_for_width(&s, id));
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "line_group": "0.7"}));
    let jobs = begin_together(&mut s);
    assert_eq!(jobs.len(), 2);
    for done in run_together(jobs).into_iter().rev() {
        assert!(finish(&mut s, done));
    }
    let after = settled(&mut s, sheet);
    assert_ne!(bytes(&before.scene), bytes(&after.scene));
    assert_eq!(bytes(&after.scene), bytes(&built(&s, sheet).scene));
    for (id, input) in views.into_iter().zip(inputs) {
        assert!(Arc::ptr_eq(&input, &projection_for_width(&s, id)));
    }
}

#[test]
fn line_width_respects_the_cache_budget_and_cancelled_jobs() {
    let (mut s, sheet, [front, _]) = front_and_top();
    settled(&mut s, sheet);
    assert!(s.drawing_scenes.widths.is_empty(), "small exact views normally keep no extra projection");
    s.drawing_scenes.width_min_bytes = Some(0);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"line_group": "0.7"}}));
    let cancelled = begin(&mut s).unwrap().run();
    cancel(&mut s);
    assert!(!finish(&mut s, cancelled));
    assert!(s.drawing_scenes.widths.is_empty());
    let hot = settled(&mut s, sheet);
    let bytes_held: usize = s.drawing_scenes.widths.iter().map(|(_, _, source)| source.bytes).sum();
    assert!(bytes_held > 0);
    s.drawing_scenes.keep_within(bytes_held - 1);
    let now: usize = s.drawing_scenes.widths.iter().map(|(_, _, source)| source.bytes).sum();
    assert!(now < bytes_held);
    s.drawing_scenes.keep_within(0);
    assert!(s.drawing_scenes.widths.is_empty());
    assert_eq!(bytes(&hot.scene), bytes(&settled(&mut s, sheet).scene));
}

fn add_full_section(s: &mut Session, front: u64, x: f64) -> u64 {
    let line = json!({"kind": "full", "points": [[x, -10.0], [x, 30.0]], "arrows": "right"});
    let made = run(s, "drawing.view.section", json!({"parent": ids::encode(front), "line": line, "place": {"at": [260.0, 100.0]}}));
    ids::decode(made["view"].as_str().unwrap()).unwrap()
}

/// Making and first drawing a section takes just one pass over the cut bodies, whether the
/// command chooses the place or the caller supplies one. The paper result matches a fresh build.
#[test]
fn a_new_sections_cut_reaches_its_first_drawing() {
    use crate::drawing_view::SECTION_RUNS;
    for (kind, points, explicit) in [
        ("full", json!([[10, -10], [10, 30]]), false),
        ("half", json!([[-10, 10], [50, 10], [50, 70]]), true),
        ("offset", json!([[30, -10], [30, 10], [70, 10], [70, 30]]), false),
    ] {
        let (mut s, sheet, [front, _]) = front_and_top();
        let line = json!({"kind": kind, "points": points, "arrows": "right"});
        let mut request = json!({"parent": ids::encode(front), "line": line});
        if explicit {
            request["place"] = json!({"at": [260.0, 100.0]});
        }
        SECTION_RUNS.set(0);
        let made = run(&mut s, "drawing.view.section", request);
        let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
        assert_eq!(SECTION_RUNS.get(), 1, "{kind}: contact, placement and reply");
        let d = s.drawing("test").unwrap().clone();
        if explicit {
            settled(&mut s, sheet);
        }
        let hot = as_shown(&mut s, &d, sheet).unwrap();
        assert_eq!(SECTION_RUNS.get(), 1, "{kind}: the first drawing");
        let b = crate::drawing_view::on_sheet(&s, &d, section, "test").unwrap().boundary;
        assert_eq!(made["boundary_mm"], json!({"min": [b.min.x, b.min.y], "max": [b.max.x, b.max.y]}));
        assert_eq!(bytes(&hot.scene), bytes(&built(&s, sheet).scene));
    }
}

#[test]
fn editing_a_section_before_its_first_drawing_discards_the_original_cut() {
    use crate::drawing_view::SECTION_RUNS;
    let (mut s, sheet, [front, _]) = front_and_top();
    let section = add_full_section(&mut s, front, 10.0);
    let line = json!({"kind": "full", "points": [[-10, 10], [110, 10]], "arrows": "right"});
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(section), "set": {"line": line}}));
    let d = s.drawing("test").unwrap().clone();
    SECTION_RUNS.set(0);
    let hot = as_shown(&mut s, &d, sheet).unwrap();
    assert_eq!(SECTION_RUNS.get(), 1, "the new line cuts again");
    assert_eq!(bytes(&hot.scene), bytes(&built(&s, sheet).scene));
}

#[test]
fn cancelling_a_new_section_leaves_no_cut_for_the_first_drawing() {
    let (mut s, _, [front, _]) = front_and_top();
    let before = s.drawing("test").unwrap().clone();
    let line = json!({"kind": "full", "points": [[10, -10], [10, 30]], "arrows": "right"});
    let request = json!({"parent": ids::encode(front), "line": line, "place": {"at": [260.0, 100.0]}});
    let progress = Arc::new(solidcraft_doc::progress::Progress::default());
    progress.cancel();
    let result = solidcraft_doc::progress::watch(progress, || s.execute("drawing.view.section", &request));
    assert!(matches!(result, Err(crate::EngineError::Cancelled(_))));
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert!(s.drawing_scenes.section_prepared.recent.is_empty());
}

/// Cancel after measurement and staging, immediately before Session decides whether the edit sticks.
#[test]
fn a_late_cancel_preserves_the_previous_section_cache() {
    let (mut s, _, [front, _]) = front_and_top();
    let previous = add_full_section(&mut s, front, 30.0);
    let before = s.drawing("test").unwrap().clone();
    let kept = |s: &Session| s.drawing_scenes.section_prepared.recent.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    assert_eq!(kept(&s), vec![previous]);
    let line = json!({"kind": "full", "points": [[10, -10], [10, 30]], "arrows": "right"});
    let request = json!({"parent": ids::encode(front), "line": line, "place": {"at": [260.0, 100.0]}});
    let progress = Arc::new(solidcraft_doc::progress::Progress::default());
    CANCEL_STAGED_SECTION.set(true);
    let result = solidcraft_doc::progress::watch(progress, || s.execute("drawing.view.section", &request));
    assert!(!CANCEL_STAGED_SECTION.replace(false));
    assert!(matches!(result, Err(crate::EngineError::Cancelled(_))));
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert!(s.drawing_scenes.staged_section.is_none());
    assert_eq!(kept(&s), vec![previous]);
}

/// What a sheet keeps, all its stores together, stays within the bytes it may keep: it lets go of
/// the section drawn longest ago first and of the design's own store last, of each kind in turn
/// (the scenes `hlr` drew last), and a sheet read again after it let go of everything is the same.
#[test]
fn a_sheet_keeps_within_its_bytes_the_oldest_section_going_first() {
    use crate::drawing_view::KeptKind;
    let (mut s, sheet, [front, _]) = front_and_top();
    for x in [30.0, 40.0, 50.0] {
        add_full_section(&mut s, front, x);
    }
    let read = |s: &mut Session| {
        let d = s.drawing("test").unwrap().clone();
        bytes(&as_shown(s, &d, sheet).unwrap().scene)
    };
    let first = read(&mut s);
    let held = |s: &Session, kind: KeptKind| -> Vec<usize> {
        let cache = &s.drawing_scenes;
        let sections = cache.section_prepared.recent.iter().rev().map(|(_, sp)| sp.prepared.kept_bytes(kind));
        sections.chain(cache.prepared.as_ref().map(|p| p.kept_bytes(kind))).collect()
    };
    let total = |s: &Session| KeptKind::ALL.iter().map(|kind| held(s, *kind).iter().sum::<usize>()).sum::<usize>();
    let prepared = held(&s, KeptKind::Prepared);
    assert!(prepared.len() == 4 && prepared.iter().all(|b| *b > 0), "{prepared:?}");
    let found = held(&s, KeptKind::Found);
    // One byte too many: the oldest section lets go of its prepared bodies, and nothing else goes.
    let before = total(&s);
    s.drawing_scenes.keep_within(before - 1);
    let after = held(&s, KeptKind::Prepared);
    // Its prepared bodies go; their edge flags, a few bytes, stay while they fit.
    assert!(after[0] < 64 && after[0] < prepared[0], "{after:?}");
    assert_eq!(after[1..], prepared[1..]);
    assert_eq!(held(&s, KeptKind::Found), found, "the scenes go last");
    assert!(total(&s) < before);
    s.drawing_scenes.keep_within(0);
    assert_eq!(total(&s), 0);
    assert_eq!(read(&mut s), first, "a sheet read after it let go of everything is the same");
}

/// Reading a sheet directly (`drawing.scene` / `drawing.check`, without the window provider)
/// reuses prepared bodies and scale-independent HLR drawings across scale changes for both regular
/// views and section views, and stays byte-identical to a fresh build.
#[test]
fn as_shown_reuses_prepared_and_projected_lines_across_scale_changes() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let sections = [30.0, 40.0, 50.0].map(|x| add_full_section(&mut s, front, x));
    let [section, ..] = sections;

    let read = |s: &mut Session| -> (String, usize, std::collections::BTreeMap<u64, (usize, usize)>) {
        let d = s.drawing("test").unwrap().clone();
        super::built_views::take();
        let shown = as_shown(s, &d, sheet).unwrap();
        let drawn = super::built_views::take();
        assert!(
            s.drawing_scenes.prepared.as_ref().is_some_and(|prepared| !prepared.holds_meshes()),
            "regular prepared meshes are released after as_shown"
        );
        for (_, sp) in &s.drawing_scenes.section_prepared.recent {
            assert!(!sp.prepared.holds_meshes(), "section prepared meshes are released after as_shown");
        }
        let stats = shown.views.iter().filter_map(|view| view.stats.map(|st| (view.view, (st.prepared, st.scenes)))).collect();
        (bytes(&shown.scene), drawn, stats)
    };

    // First read prepares the block once for front and top, and separately for each section.
    let (first, drawn, stats) = read(&mut s);
    assert_eq!(drawn, 5);
    for id in sections {
        assert_eq!(stats.get(&id), Some(&(1, 1)));
    }
    assert_eq!(stats[&front].0 + stats[&top].0, 1, "regular views share one prepared block: {stats:?}");
    assert_eq!((stats[&front].1, stats[&top].1), (1, 1));
    assert_eq!(first, bytes(&built(&s, sheet).scene));

    // Second read at the same scale reuses cached views completely.
    let (again, drawn, _) = read(&mut s);
    assert_eq!(drawn, 0);
    assert_eq!(again, first);

    // All sections reuse their cuts even after the body evicts earlier cuts from its two-entry cache.
    for scale in ["1:1", "1:3"] {
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": scale}}));
        let (scaled, drawn, stats) = read(&mut s);
        assert_eq!(drawn, 5, "scale {scale} redraws every view");
        for id in [front, top].into_iter().chain(sections) {
            assert_eq!(stats[&id], (0, 0), "scale {scale} must reuse preparations and HLR for view {id}");
        }
        assert_eq!(scaled, bytes(&built(&s, sheet).scene), "scale {scale} must stay byte-identical to a fresh build");
    }

    // Moving the section cutting line invalidates that section's cached cut without disturbing regular views.
    let mut d = (**s.drawing("test").unwrap()).clone();
    let rec = d.views.iter_mut().find(|v| v.id == section).unwrap();
    let ViewKind::Section { line, .. } = &mut Arc::make_mut(rec).kind else { panic!("section view") };
    *line = solidcraft_doc::drawing::cutting_line::CuttingLine::new(
        solidcraft_doc::drawing::cutting_line::SectionKind::Full,
        vec![Vec2::new(25.0, -10.0), Vec2::new(25.0, 30.0)],
        solidcraft_doc::drawing::cutting_line::ArrowSide::Right,
    )
    .unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    let (recut, drawn, stats) = read(&mut s);
    assert_eq!(drawn, 1, "only the section view redraws when its cutting line moves");
    assert_eq!(stats[&section], (1, 1), "moved cut re-prepares and re-projects the section body");
    assert_eq!(recut, bytes(&built(&s, sheet).scene));

    // A new scale edit after moving the cutting line reuses the new cut's HLR drawing.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:4"}}));
    let (rescaled, drawn, stats) = read(&mut s);
    assert_eq!(drawn, 5);
    for id in [front, top].into_iter().chain(sections) {
        assert_eq!(stats[&id], (0, 0), "rescaled view {id}");
    }
    assert_eq!(rescaled, bytes(&built(&s, sheet).scene));

    // Deleting the section view prunes its section_prepared entry.
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let view_item = json!({"type": "drawing", "drawing": drawing, "object": ids::encode(section)});
    run(&mut s, "selection.delete", json!({"items": [view_item], "contents": "delete"}));
    let (after_delete, _, _) = read(&mut s);
    assert!(!s.drawing_scenes.section_prepared.recent.iter().any(|(id, _)| *id == section));
    assert_eq!(after_delete, bytes(&built(&s, sheet).scene));
}

/// The window provider also reuses a section view's prepared cut body and HLR drawing across scale
/// changes without disturbing the sheet's uncut `PreparedBodies`.
#[test]
fn window_section_view_reuses_prepared_and_projected_lines_across_scale_changes() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let sections = [30.0, 40.0, 50.0].map(|x| add_full_section(&mut s, front, x));

    let drawn = |s: &mut Session| -> (String, std::collections::BTreeMap<u64, (usize, usize)>) {
        extract(s, sheet).unwrap();
        while let Some(job) = begin(s) {
            assert!(finish(s, job.run()));
        }
        assert!(s.drawing_scenes.prepared.as_ref().is_some_and(|prepared| !prepared.holds_meshes()));
        for id in sections {
            assert!(s.drawing_scenes.section_prepared.recent.iter().any(|(kept, sp)| *kept == id && !sp.prepared.holds_meshes()));
        }
        let shown = extract(s, sheet).unwrap();
        let stats = shown.views.iter().filter_map(|view| view.stats.map(|st| (view.view, (st.prepared, st.scenes)))).collect();
        (bytes(&shown.scene), stats)
    };

    let (first, stats) = drawn(&mut s);
    for id in sections {
        assert_eq!(stats.get(&id), Some(&(1, 1)));
    }
    assert_eq!(stats[&front].0 + stats[&top].0, 1, "regular views share one prepared block: {stats:?}");
    assert_eq!((stats[&front].1, stats[&top].1), (1, 1));
    assert_eq!(first, bytes(&built(&s, sheet).scene));

    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
    let (scaled, stats) = drawn(&mut s);
    for id in [front, top].into_iter().chain(sections) {
        assert_eq!(stats[&id], (0, 0), "rescaled view {id}");
    }
    assert_eq!(scaled, bytes(&built(&s, sheet).scene));
}

#[test]
fn a_sheet_read_bounds_retained_section_caches() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let mut sections = Vec::new();
    for offset in 0..=super::MAX_CACHED_SECTIONS {
        sections.push(add_full_section(&mut s, front, 30.0 + offset as f64));
    }
    let d = s.drawing("test").unwrap().clone();
    let shown = as_shown(&mut s, &d, sheet).unwrap();
    assert_eq!(bytes(&shown.scene), bytes(&built(&s, sheet).scene));
    let kept: Vec<_> = s.drawing_scenes.section_prepared.recent.iter().map(|(id, _)| *id).collect();
    sections.sort_unstable();
    assert_eq!(kept, sections[1..].iter().rev().copied().collect::<Vec<_>>());
}

/// Only the latest request's lines are taken: asking again leaves the earlier result to be
/// dropped, whichever comes back first.
#[test]
fn only_the_latest_request_is_taken() {
    for latest_first in [false, true] {
        let (mut s, sheet, _) = front_and_top();
        extract(&mut s, sheet).unwrap();
        let earlier = begin(&mut s).unwrap().run();
        let latest = begin(&mut s).unwrap().run();
        let was = untouched(&mut s, sheet);
        if latest_first {
            assert!(finish(&mut s, latest));
            assert!(!finish(&mut s, earlier));
        } else {
            assert!(!finish(&mut s, earlier));
            assert_eq!(untouched(&mut s, sheet), was);
            assert!(finish(&mut s, latest));
        }
        assert_eq!((extract(&mut s, sheet).unwrap().stale.len(), s.drawing_scenes.projections), (1, 1));
    }
}

/// @0xlillith's four orders at the point a job's lines come back (#4892 W14): after an edit of the
/// drawing or of the model, after an edit and its undo (the view as it was, the design not), after
/// the drawing is closed and opened again, and after a cancel, they are dropped. Dropped, they
/// change nothing on the sheet or in the design, and the next request draws the view as it is now.
#[test]
fn a_job_is_dropped_after_an_edit_an_undo_a_reopen_or_a_cancel() {
    let scale = |s: &mut Session, set: &str| {
        let front = s.drawing("test").unwrap().views[0].id;
        drop(run(s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": set}})));
    };
    let reopen = |s: &mut Session| {
        let drawing = ids::encode(s.open_drawing.unwrap());
        run(s, "drawing.close", json!({}));
        drop(run(s, "drawing.open", json!({"drawing": drawing})));
    };
    // Each starts from the block with a tower added since `checkpoint`.
    let orders: [(&str, &dyn Fn(&mut Session, &Value)); 5] = [
        ("an edit of the drawing", &|s, _| scale(s, "1:5")),
        ("an edit of the model", &|s, checkpoint| drop(run(s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint})))),
        ("an edit and its undo", &|s, _| {
            scale(s, "1:5");
            drop(run(s, "edit.undo", json!({})));
        }),
        ("closing and opening the drawing", &|s, _| reopen(s)),
        ("a cancel", &|s, _| cancel(s)),
    ];
    for (order, after) in orders {
        let (mut s, sheet, _) = front_and_top();
        let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
        let drawing = ids::encode(s.open_drawing.unwrap());
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new"}));
        run(&mut s, "drawing.open", json!({"drawing": drawing}));
        settled(&mut s, sheet);
        scale(&mut s, "1:1");
        let done = begin(&mut s).unwrap().run();
        after(&mut s, &checkpoint);
        let was = untouched(&mut s, sheet);
        assert!(!finish(&mut s, done), "{order}");
        assert_eq!(untouched(&mut s, sheet), was, "{order}");
        assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene), "{order}");
    }
}

/// A shaded block and a second body beside it, the front view at 1:1 centred at (200, 150) drawing
/// them both: the session, the sheet and the view.
fn shaded_front_of_two() -> (Session, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [200, 0, 0], "body_name": "Spare", "operation": "new"}));
    run(&mut s, "drawing.create", json!({}));
    let p = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200.0, 150.0], "visual_style": "shaded"});
    let id = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    (s, sheet, id)
}

/// A change to what is shown alone, as a click on the sheet or the browser's eye makes it: it moves
/// the session's revision, not the design or the model (#36127).
fn only_what_is_shown_changes() -> [(&'static str, Box<dyn Fn(&mut Session, u64)>); 2] {
    [
        (
            "a selection",
            Box::new(|s, view| {
                let item = json!({"type": "drawing", "drawing": ids::encode(s.open_drawing.unwrap()), "object": ids::encode(view)});
                assert_eq!(run(s, "select.set", json!({"items": [item]}))["selected"], 1);
            }),
        ),
        ("hiding a body", Box::new(|s, _| drop(run(s, "browser.visibility", json!({"items": ["Spare"], "visible": false}))))),
    ]
}

/// A selection or a hidden body while a view's lines are worked out doesn't throw them away (#36127):
/// the model they were drawn from is the model now. They are taken, the view is up to date and drawn
/// once, and the sheet is the built one.
#[test]
fn a_job_is_kept_after_a_selection_or_a_hide() {
    for (order, after) in only_what_is_shown_changes() {
        let (mut s, sheet, view) = shaded_front_of_two();
        extract(&mut s, sheet).unwrap();
        let done = begin(&mut s).unwrap().run();
        let revision = s.revision;
        after(&mut s, view);
        assert_ne!(s.revision, revision, "{order} moves the revision");
        assert!(finish(&mut s, done), "{order}");
        assert!(!extract(&mut s, sheet).unwrap().stale.contains(&view), "{order}");
        assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene), "{order}");
        assert_eq!(s.drawing_scenes.projections, 1, "{order}: drawn once");
    }
}

/// The same for a picture's setup (#36127): a selection or a hidden body leaves it taken.
#[test]
fn a_pictures_setup_is_kept_after_a_selection_or_a_hide() {
    for (order, after) in only_what_is_shown_changes() {
        let (mut s, sheet, view) = shaded_front_of_two();
        let mut answer = extract(&mut s, sheet).unwrap();
        while !answer.stale.is_empty() {
            let done = begin(&mut s).unwrap().run();
            assert!(finish(&mut s, done));
            answer = extract(&mut s, sheet).unwrap();
        }
        let job = begin(&mut s).expect("its picture's setup");
        assert!(matches!(job.0, Work::Picture(_)), "{order}");
        let done = job.run();
        let revision = s.revision;
        after(&mut s, view);
        assert_ne!(s.revision, revision, "{order} moves the revision");
        assert!(finish(&mut s, done), "{order}");
        assert!(s.drawing_scenes.picturing.as_ref().is_some_and(|p| !p.rows.preparing()), "{order}: its triangles placed");
        assert!(begin(&mut s).is_none(), "{order}: set up, its bands are step's");
        assert_eq!(s.drawing_scenes.projections, 1, "{order}: the lines are not drawn again");
    }
}

/// A view that shows only what the design shows still drops its job when a body it draws is hidden
/// meanwhile: it resolves differently (#22107, #36127), unlike a selection.
#[test]
fn a_job_of_a_view_that_follows_the_design_is_dropped_after_a_hide() {
    let mut s = carcass_and_door();
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let made =
        run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "scale": "1:2", "position_mm": [100.0, 200.0], "shows": "design"}));
    let view = ids::decode(made["view"].as_str().unwrap()).unwrap();
    extract(&mut s, sheet).unwrap();
    let done = begin(&mut s).unwrap().run();
    run(&mut s, "browser.visibility", json!({"items": ["Door"], "visible": false}));
    assert!(!finish(&mut s, done));
    assert_eq!(s.drawing_scenes.projections, 0);
    assert_eq!(extract(&mut s, sheet).unwrap().stale, vec![view]);
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
}

/// A result is dropped too when what it was asked from changes without the session's revision
/// moving: the view as it resolves now (a drawing put in place whole), or the model's world state
/// (a move not captured yet, cleared directly).
#[test]
fn a_job_is_dropped_when_its_view_or_the_model_changed_unannounced() {
    let (mut s, sheet, [front, _]) = front_and_top();
    extract(&mut s, sheet).unwrap();
    let done = begin(&mut s).unwrap().run();
    let mut d = (**s.drawing("test").unwrap()).clone();
    let at = d.views.iter().position(|v| v.id == front).unwrap();
    let mut view = (*d.views[at]).clone();
    view.settings.scale = Some("1:5".parse().unwrap());
    d.views[at] = Arc::new(view);
    s.doc_mut().put_drawing(Arc::new(d));
    let revision = s.revision;
    assert!(!finish(&mut s, done));
    assert_eq!((s.revision, s.drawing_scenes.projections), (revision, 0), "the view");

    let (mut s, sheet, cube) = cube_on_block();
    in_the_model(&mut s, "occurrence.move", json!({"occurrence": cube, "translate": [30, 0, 0], "capture": false}));
    extract(&mut s, sheet).unwrap();
    let done = begin(&mut s).unwrap().run();
    s.pending_moves.clear();
    let revision = s.revision;
    assert!(!finish(&mut s, done));
    assert_eq!((s.revision, s.drawing_scenes.projections), (revision, 0), "the model");
}

/// An occurrence move not captured yet is left out, as dimensions leave it out: a sheet built for
/// an export and the provider's scene both draw the cube on the block where the design places it,
/// as before the move. Once the move is captured, both draw it.
#[test]
fn an_uncaptured_move_is_drawn_where_the_design_places_the_part() {
    let (mut s, sheet, cube) = cube_on_block();
    let placed = settled(&mut s, sheet);
    in_the_model(&mut s, "occurrence.move", json!({"occurrence": cube, "translate": [30, 0, 0], "capture": false}));
    assert_eq!(s.pending_moves.len(), 1);
    assert_eq!(bytes(&built(&s, sheet).scene), bytes(&placed.scene));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&placed.scene));
    in_the_model(&mut s, "component.capture_position", json!({}));
    let captured = settled(&mut s, sheet);
    assert_ne!(bytes(&captured.scene), bytes(&placed.scene));
    assert_eq!(bytes(&captured.scene), bytes(&built(&s, sheet).scene));
}

/// A dimension's layout with an occurrence move not captured yet is where the sheet draws it: the
/// block's front bottom edge, with the cube moved 30 up and not captured. The design still places the
/// cube on the block, so the front view's outline is still x 0 to 100 and z 0 to 30, its middle
/// (50, 15) on (150, 150) at 1:2: the edge at y 150 - 15 / 2 = 142.5, from x 150 - 25 = 125 to 175,
/// and its line 10 below, at 132.5, the extension lines from the gap below the edge (141.5) to the
/// overshoot past the line (130.5). Inspect's layout is the one it had before the move, and its tips,
/// extension lines and text's first corner are the built sheet's, exactly. (Moved and captured, the
/// cube would reach z 60 and move the view's middle to z 30.)
#[test]
fn a_dimensions_layout_with_a_move_not_captured_is_where_the_sheet_draws_it() {
    let (mut s, sheet, cube) = cube_on_block();
    let front = s.drawing("test").unwrap().views.iter().find(|v| matches!(v.kind, ViewKind::Base { .. })).unwrap().id;
    let id = front_edge(&mut s, front);
    let layout = |s: &mut Session| run(s, "drawing.dimension.inspect", json!({"dimension": ids::encode(id)}))["layout"].clone();
    let before = layout(&mut s);
    in_the_model(&mut s, "occurrence.move", json!({"occurrence": cube, "translate": [0, 0, 30], "capture": false}));
    assert_eq!(s.pending_moves.len(), 1);
    let now = layout(&mut s);
    assert_eq!(now, before, "as before the move");

    let point = |v: &Value| Vec2::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap());
    let line = |v: &Value| v.as_array().unwrap().iter().map(point).collect::<Vec<Vec2>>();
    let tips: Vec<Vec2> = now["arrows"].as_array().unwrap().iter().map(|arrow| point(&arrow["tip"])).collect();
    let near = |a: &[Vec2], b: &[Vec2]| a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.dist(*q) < 1e-9);
    assert!(near(&tips, &[Vec2::new(125.0, 132.5), Vec2::new(175.0, 132.5)]), "{now}");
    // In the order the edge's ends are read, whichever that is.
    let extensions: Vec<Vec<Vec2>> = now["extension_lines"].as_array().unwrap().iter().map(line).collect();
    let left = [Vec2::new(125.0, 141.5), Vec2::new(125.0, 130.5)];
    assert!(extensions.len() == 2 && extensions.iter().any(|extension| near(extension, &left)), "{now}");

    let built = built(&s, sheet);
    let group = group_of(&built.scene, id);
    let (mut strokes, mut drawn_tips, mut origins): (Vec<Vec<Vec2>>, _, _) = (Vec::new(), Vec::new(), Vec::new());
    for item in &group.items {
        match item {
            Item::Stroke { path, .. } => strokes.push(path.iter().map(|seg| seg.start()).chain(path.last().map(|seg| seg.end())).collect()),
            Item::Fill { region } => drawn_tips.push(region.outer.segs[0].start()),
            Item::Text(text) => origins.push(text.origin),
            Item::Picture(_) => {}
        }
    }
    assert_eq!(tips, drawn_tips);
    assert!(extensions.iter().all(|extension| strokes.contains(extension)), "{extensions:?} {strokes:?}");
    let firsts: Vec<Vec2> = now["text_boxes"].as_array().unwrap().iter().map(|corners| point(&corners[0])).collect();
    assert_eq!(firsts, origins);
}

/// Seeded mixes of edits, undos, redos, steps and jobs begun, run, cancelled and taken in any
/// order: once nothing is waiting, the provider's scene is always the built one, byte for byte.
#[test]
fn seeded_edits_steps_and_jobs_always_end_at_the_built_scene() {
    let pick = |seed: u64, salt: u64, n: u64| ((seed ^ salt).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33) % n;
    for seed in 1..=24u64 {
        let (mut s, sheet, [front, top]) = front_and_top();
        let edit =
            |s: &mut Session, view: u64, set: Value| s.execute("drawing.view.edit", &json!({"view": ids::encode(view), "set": set})).map(|_| ());
        let mut running = Vec::new();
        for i in 0..16u64 {
            let scale = ["1:1", "1:2", "1:5"][pick(seed, 200 + i, 3) as usize];
            let _ = match pick(seed, i, 9) {
                0 => edit(&mut s, front, json!({"scale": scale})),
                1 => edit(&mut s, top, json!({"place": {"aligned": 200.0 + 10.0 * pick(seed, 100 + i, 5) as f64}})),
                2 => s.execute("edit.undo", &json!({})).map(|_| ()),
                3 => s.execute("edit.redo", &json!({})).map(|_| ()),
                4 => {
                    step(&mut s);
                    Ok(())
                }
                5 => extract(&mut s, sheet).map(drop),
                6 => {
                    running.extend(begin(&mut s).map(Job::run));
                    Ok(())
                }
                7 if !running.is_empty() => {
                    let done = running.remove(pick(seed, 300 + i, running.len() as u64) as usize);
                    finish(&mut s, done);
                    Ok(())
                }
                _ => {
                    cancel(&mut s);
                    Ok(())
                }
            };
        }
        for done in running {
            finish(&mut s, done);
        }
        let end = settled(&mut s, sheet);
        assert!(end.stale.is_empty(), "seed {seed}");
        assert_eq!(bytes(&end.scene), bytes(&built(&s, sheet).scene), "seed {seed}");
    }
}

/// A note on sheet `sheet` at `at`, saying `content`: its id.
fn sheet_note(s: &mut Session, sheet: u64, at: [f64; 2], content: Value) -> u64 {
    let added = run(s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": at, "content": content}));
    ids::decode(added["note"].as_str().unwrap()).unwrap()
}

/// A note `at` from view `view`'s centre, saying `content`; on its model edge through `on` when given.
fn view_note(s: &mut Session, view: u64, on: Option<[f64; 3]>, at: [f64; 2], content: Value) -> u64 {
    let v = ids::encode(view);
    let anchor = on.map_or_else(|| json!({"view": v}), |point| json!({"edge": {"view": v, "edge": point}}));
    let added = run(s, "drawing.note.add", json!({"anchor": anchor, "at": at, "content": content}));
    ids::decode(added["note"].as_str().unwrap()).unwrap()
}

/// A group's text, run by run, and its arrowheads' tips.
fn text_and_tips(group: &Group) -> (Vec<String>, Vec<Vec2>) {
    let (mut texts, mut tips) = (Vec::new(), Vec::new());
    for item in &group.items {
        match item {
            Item::Text(run) => texts.push(run.text.clone()),
            Item::Fill { region } => tips.push(region.outer.segs[0].start()),
            _ => {}
        }
    }
    (texts, tips)
}

/// "Sheet {number} of {count}": a note's fields, read for its sheet.
fn sheet_of_count() -> Value {
    json!([{"text": "Sheet "}, {"field": {"source": "sheet", "key": "number"}}, {"text": " of "}, {"field": {"source": "sheet", "key": "count"}}])
}

/// Notes are drawn: a view's with its view's dimensions, after its views, and the sheet's after them,
/// each its text, its fields read; one on an edge with its leader's arrowhead on the edge's middle on
/// paper. `build`, the provider and `drawing.scene` agree; `dimensions` lists only dimensions; a point
/// on a note's text hits it.
#[test]
fn notes_are_drawn_on_the_sheet_and_on_their_views() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let dimension = top_edge(&mut s, front);
    let general = sheet_note(&mut s, sheet, [60.0, 40.0], json!("General note"));
    let field = view_note(&mut s, front, None, [0.0, -30.0], sheet_of_count());
    let edge = view_note(&mut s, front, Some([50.0, 0.0, 0.0]), [60.0, -40.0], json!("Deburr"));
    let built = built(&s, sheet);
    let after_views: Vec<(u64, ObjectKind)> = built
        .scene
        .groups
        .iter()
        .map(|g| (g.object, g.kind))
        .skip_while(|(_, k)| matches!(k, ObjectKind::DrawingBorder | ObjectKind::View))
        .collect();
    // The views' own from the top of the sheet down (the edge's leader reaches up to the view), then the sheet's.
    let from_the_top = [dimension, edge, field, general];
    let kinds = [ObjectKind::Dimension, ObjectKind::Note, ObjectKind::Note, ObjectKind::Note];
    assert_eq!(after_views, from_the_top.into_iter().zip(kinds).collect::<Vec<_>>());
    assert_eq!(text_and_tips(group_of(&built.scene, field)), (vec!["Sheet 1 of 1".to_string()], Vec::new()));
    assert_eq!(text_and_tips(group_of(&built.scene, general)).0, vec!["General note".to_string()]);
    // The front view at 1:2 centred at (150, 150) on the block's middle (50, 10): its bottom edge's
    // middle at (150, 145).
    let (texts, tips) = text_and_tips(group_of(&built.scene, edge));
    assert_eq!(texts, vec!["Deburr".to_string()]);
    assert!(tips.len() == 1 && tips[0].dist(Vec2::new(150.0, 145.0)) < 1e-9, "{tips:?}");
    // Its text starts at its place from the view's centre, (150, 150) + (60, -40), as a new note's
    // does (left): one line, its capitals 3.5 mm high, so its baseline 1.75 mm below the middle.
    let starts: Vec<Vec2> =
        group_of(&built.scene, edge).items.iter().filter_map(|i| if let Item::Text(run) = i { Some(run.origin) } else { None }).collect();
    assert!(starts.len() == 1 && (starts[0].y - 108.25).abs() < 1e-9 && (starts[0].x - 210.0).abs() < 1e-9, "{starts:?}");
    assert!(built.notes.iter().all(|n| n.drawn && n.status == solidcraft_doc::drawing::dimension::Status::Ok), "{:?}", built.notes);
    assert_eq!(built.notes.last().map(|n| (n.note, n.view)), Some((general, None)));

    let provided = settled(&mut s, sheet);
    assert_eq!((bytes(&provided.scene), &provided.notes), (bytes(&built.scene), &built.notes));
    let reply = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!(reply["dimensions"].as_array().map(Vec::len), Some(1), "{reply}");
    let notes: Vec<(Value, Option<Value>)> = reply["notes"].as_array().unwrap().iter().map(|n| (n["note"].clone(), n.get("view").cloned())).collect();
    assert_eq!(notes.len(), 3);
    assert!(notes.contains(&(json!(ids::encode(general)), None)) && notes.contains(&(json!(ids::encode(edge)), Some(json!(ids::encode(front))))));
    let export = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert_eq!(export["notes"], reply["notes"]);
    // The general note starts at its place, (60, 40), so the middle of its text is half its width on.
    let ends =
        group_of(&built.scene, general).items.iter().filter_map(|i| if let Item::Text(run) = i { Some(run.origin.x + run.reach()) } else { None });
    let middle = 60.0 + (ends.fold(0.0, f64::max) - 60.0) / 2.0;
    let hit = run(&mut s, "drawing.scene.hit", json!({"sheet": ids::encode(sheet), "point_mm": [middle, 40.0]}));
    assert_eq!((&hit["hit"]["object"], &hit["hit"]["kind"]), (&json!(ids::encode(general)), &json!("note")), "{hit}");
}

/// A long note is drawn, on the sheet and on a view (B22): fifty lines of a hole table, 1,078
/// characters (past a sketch text's 1,000), each line a run in the note's group, the note drawn with
/// nothing said against it, in `build` and in `drawing.scene`'s reply alike. Before, its text was
/// refused and the note listed as drawn with an empty group.
#[test]
fn a_long_note_is_drawn_every_line() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let lines: Vec<String> = (0..50).map(|i| format!("H{} X{} Y{} DIA 1 THRU", i + 1, 2 + 2 * (i % 20), 2 + 2 * (i / 20))).collect();
    let text = lines.join("\n");
    assert_eq!(text.chars().count(), 1078);
    let on_sheet = sheet_note(&mut s, sheet, [20.0, 260.0], json!(text));
    let on_view = view_note(&mut s, front, Some([50.0, 0.0, 0.0]), [60.0, -40.0], json!(text));
    let built = built(&s, sheet);
    for note in [on_sheet, on_view] {
        assert_eq!(text_and_tips(group_of(&built.scene, note)).0, lines, "note {note}");
        let state = built.notes.iter().find(|n| n.note == note).unwrap();
        assert!(state.drawn && state.why.is_none(), "{state:?}");
    }
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let notes = reply["notes"].as_array().unwrap();
    assert!(notes.len() == 2 && notes.iter().all(|n| n["drawn"] == json!(true) && n.get("why").is_none_or(Value::is_null)), "{notes:?}");
}

#[test]
fn long_single_line_notes_are_drawn_in_full() {
    for (byte_count, text) in [
        (4001, format!("{}B", "A".repeat(4000))),
        (4096, format!("{}B", "A".repeat(4095))),
        (4001, format!("A{}", "Ø".repeat(2000))),
        (4096, format!("A{}B", "Ø".repeat(2047))),
    ] {
        assert_eq!(text.len(), byte_count);
        let (mut s, sheet, [front, _]) = front_and_top();
        let on_sheet = sheet_note(&mut s, sheet, [20.0, 260.0], json!(text));
        let on_view = view_note(&mut s, front, Some([50.0, 0.0, 0.0]), [60.0, -40.0], json!(text));
        let built = built(&s, sheet);
        let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
        let notes = reply["notes"].as_array().unwrap();
        for (note, leader_count) in [(on_sheet, 0), (on_view, 1)] {
            let label = (byte_count, text.is_ascii(), note);
            let state = built.notes.iter().find(|n| n.note == note).unwrap();
            assert!(state.drawn && state.why.is_none(), "{label:?}: {state:?}");
            let reported = notes.iter().find(|n| n["note"] == json!(ids::encode(note))).unwrap();
            assert!(reported["drawn"] == json!(true) && reported.get("why").is_none_or(Value::is_null), "{label:?}: {reported}");
            let (runs, tips) = text_and_tips(group_of(&built.scene, note));
            assert_eq!(runs.concat(), text, "{label:?}");
            assert_eq!(tips.len(), leader_count, "{label:?}");
        }
    }
}

/// Only a group with nothing in it that says why is left blank: one that draws something, or draws
/// nothing for no fault (a field with no value), is drawn as before.
#[test]
fn only_an_empty_group_that_says_why_is_left_blank() {
    let empty = Group { object: 1, kind: ObjectKind::Note, items: Vec::new() };
    let line = Item::Stroke { path: vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::X }], closed: false, width_mm: 0.25, pattern: None };
    let drawing = Group { items: vec![line], ..empty.clone() };
    assert!(left_blank(&empty, Some("a text on paper is at most 4096 characters")));
    assert!(!left_blank(&empty, None));
    assert!(!left_blank(&drawing, Some("its leader ends too near its text to draw")));
}

/// Moving a view moves its notes, their same lines moved to its new centre, and projects nothing; the sheet's note stays.
/// A second sheet changes the count both notes read, though neither note nor the view changed.
#[test]
fn a_views_notes_move_with_it_and_read_their_fields_again() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let general = sheet_note(&mut s, sheet, [60.0, 40.0], sheet_of_count());
    let field = view_note(&mut s, front, None, [0.0, -30.0], sheet_of_count());
    let edge = view_note(&mut s, front, Some([50.0, 0.0, 0.0]), [60.0, -40.0], json!("Deburr"));
    let before = settled(&mut s, sheet);
    // Each view note is kept centred on its view, and the scene moves it to the view's centre.
    let kept = |s: &Session, id: u64| s.drawing_scenes.dimensions[&id].drawn.group.clone().unwrap();
    let was = [field, edge].map(|id| kept(&s, id));
    let projections = s.drawing_scenes.projections;
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [170.0, 130.0]}}}));
    let after = settled(&mut s, sheet);
    assert_eq!(s.drawing_scenes.projections, projections, "a move projects nothing");
    for (id, was) in [field, edge].into_iter().zip(was) {
        assert_eq!(bytes_of(&kept(&s, id)), bytes_of(&was), "{id}: the same lines");
        assert_eq!(bytes_of(group_of(&after.scene, id)), bytes_of(&moved(&was, Vec2::new(170.0, 130.0))), "{id}: moved to the view's new centre");
    }
    // Where the edge note's arrow ends on the sheet, worked out by hand: the edge's middle (50, 0, 0) at 1:2,
    // from the block's centre (50, 25, 10), is 5 below the view's new centre (170, 130).
    let tip = text_and_tips(group_of(&after.scene, edge)).1[0];
    assert!((tip.x - 170.0).abs() < 1e-9 && (tip.y - 125.0).abs() < 1e-9, "{tip:?}");
    assert_eq!(bytes_of(group_of(&after.scene, general)), bytes_of(group_of(&before.scene, general)));

    run(&mut s, "drawing.sheet.add", json!({}));
    let counted = settled(&mut s, sheet);
    for id in [field, general] {
        assert_eq!(text_and_tips(group_of(&counted.scene, id)).0, vec!["Sheet 1 of 2".to_string()], "{id}");
    }
    assert_eq!(bytes(&counted.scene), bytes(&built(&s, sheet).scene));
}

/// A note on a view with branches draws a leader to each, its first branch as its first leader. A
/// branch whose edge is lost draws nothing, and the note stays drawn and ok, its other leader kept.
#[test]
fn a_notes_branches_are_drawn_and_a_lost_one_draws_nothing() {
    let (mut s, sheet, front, _, drawing) = holed();
    let branches = json!([{"edge": [56, 0, 10]}, {"edge": [50, 0, 0]}]);
    let added =
        run(&mut s, "drawing.note.add", json!({"anchor": {"view": ids::encode(front)}, "at": [60.0, 40.0], "content": "Ream", "branches": branches}));
    let id = ids::decode(added["note"].as_str().unwrap()).unwrap();
    let before = settled(&mut s, sheet);
    let tips = text_and_tips(group_of(&before.scene, id)).1;
    // The bottom edge's middle (50, 0, 0) at 1:2 from the block's middle (50, 10) round (150, 150).
    assert!(tips.len() == 2 && tips[1].dist(Vec2::new(150.0, 145.0)) < 1e-9, "{tips:?}");
    delete_hole(&mut s, &drawing);
    let lost = settled(&mut s, sheet);
    let state = lost.notes.iter().find(|n| n.note == id).unwrap();
    assert!(state.drawn && state.status == solidcraft_doc::drawing::dimension::Status::Ok, "{state:?}");
    let tips = text_and_tips(group_of(&lost.scene, id)).1;
    assert!(tips.len() == 1 && tips[0].dist(Vec2::new(150.0, 145.0)) < 1e-9, "{tips:?}");
    assert_eq!(bytes(&lost.scene), bytes(&built(&s, sheet).scene));
}

/// A note whose edge is lost keeps its text where it was, with no leader, drawn and listed lost;
/// the rest of the sheet is drawn. Undone, its leader is back, the same bytes.
#[test]
fn a_note_whose_edge_is_lost_keeps_its_text() {
    let (mut s, sheet, front, _, drawing) = holed();
    let id = view_note(&mut s, front, Some([56.0, 0.0, 10.0]), [60.0, 40.0], json!("Ream"));
    let before = settled(&mut s, sheet);
    assert_eq!(text_and_tips(group_of(&before.scene, id)).1.len(), 1);
    delete_hole(&mut s, &drawing);
    let lost = settled(&mut s, sheet);
    let state = lost.notes.iter().find(|n| n.note == id).unwrap();
    assert!(state.drawn && matches!(state.status, solidcraft_doc::drawing::dimension::Status::Lost(..)), "{state:?}");
    let (texts, tips) = text_and_tips(group_of(&lost.scene, id));
    assert_eq!((texts, tips.len()), (vec!["Ream".to_string()], 0));
    assert_eq!(bytes(&lost.scene), bytes(&built(&s, sheet).scene));
    let reply = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    let listed = reply["notes"].as_array().unwrap().iter().find(|n| n["note"] == json!(ids::encode(id))).cloned().unwrap();
    assert_eq!((&listed["status"], &listed["drawn"]), (&json!("lost"), &json!(true)), "{listed}");

    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(bytes_of(group_of(&settled(&mut s, sheet).scene, id)), bytes_of(group_of(&before.scene, id)));
}

/// A held deferred drawing keeps a view's note as it keeps its dimensions: closed during a change and
/// opened again, it shows the note as it was and lists it out of date, and a background export
/// writes the same; updated, the note is read again.
#[test]
fn a_held_drawing_keeps_its_notes_and_exports_them_from_a_scratch_copy() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let id = view_note(&mut s, front, Some([50.0, 0.0, 20.0]), [60.0, 40.0], json!("Top"));
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let before = settled(&mut s, sheet);
    let open = s.open_drawing.unwrap();
    run(&mut s, "drawing.close", json!({}));
    assert!(s.drawing_scenes.kept.of(open).is_some_and(|kept| kept.dimensions.contains_key(&id)), "kept at the close");
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    run(&mut s, "drawing.open", drawing);

    let held = settled(&mut s, sheet);
    assert_eq!(bytes_of(group_of(&held.scene, id)), bytes_of(group_of(&before.scene, id)), "as it was");
    assert!(listed(&mut s, sheet).contains(&json!(ids::encode(id))));
    let svg = json!({"sheet": ids::encode(sheet), "format": "svg"});
    let there = s.scratch_as_shown().execute("drawing.export", &svg).unwrap();
    let here = run(&mut s, "drawing.export", svg);
    assert_eq!((&there["svg"], &there["out_of_date"], &there["notes"]), (&here["svg"], &here["out_of_date"], &here["notes"]));

    run(&mut s, "drawing.update", json!({}));
    let now = settled(&mut s, sheet);
    assert_eq!(bytes(&now.scene), bytes(&built(&s, sheet).scene));
    assert_ne!(bytes_of(group_of(&now.scene, id)), bytes_of(group_of(&before.scene, id)), "its leader to the edge 40 tall");
    assert!(!listed(&mut s, sheet).contains(&json!(ids::encode(id))));
}

/// A held deferred drawing lists a note out of date on a view that still shows the same: after a
/// sketch (a new world state that adds no body), the top view takes the new state, up to date, but
/// its note was read from the old one. Updated, the note is read again.
#[test]
fn a_held_drawing_lists_a_note_whose_view_shows_the_same() {
    let (mut s, sheet, [_, top]) = front_and_top();
    let id = view_note(&mut s, top, None, [0.0, -30.0], json!("Top"));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    settled(&mut s, sheet);
    assert!(!listed(&mut s, sheet).contains(&json!(ids::encode(id))));
    // Closed during the change and opened again, as a held drawing is (a drawing open refuses a model change).
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Note"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "drawing.open", drawing);
    assert!(!extract(&mut s, sheet).unwrap().stale.contains(&top), "the top view shows the same");
    assert!(listed(&mut s, sheet).contains(&json!(ids::encode(id))), "held, the note is out of date");

    run(&mut s, "drawing.update", json!({}));
    settled(&mut s, sheet);
    assert!(!listed(&mut s, sheet).contains(&json!(ids::encode(id))), "updated, the note is read again");
}

/// A sheet's note edited is drawn with its new text: the scene kept for the sheet isn't shown again.
#[test]
fn a_sheet_note_edited_draws_its_new_text() {
    let (mut s, sheet, _) = front_and_top();
    let id = sheet_note(&mut s, sheet, [60.0, 40.0], json!("General note"));
    settled(&mut s, sheet);
    run(&mut s, "drawing.note.edit", json!({"note": ids::encode(id), "set": {"content": "Revised note"}}));
    let after = settled(&mut s, sheet);
    assert_eq!(text_and_tips(group_of(&after.scene, id)).0, vec!["Revised note".to_string()]);
    assert_eq!(bytes(&after.scene), bytes(&built(&s, sheet).scene));
}

/// Each body the views of a sheet draw comes with the world state of the session its view drew from
/// (#13054 on #13048): the two assembled views' with the design's, the exploded one's with its copy's.
/// `drawing.check` reads what the sheet draws from these.
#[test]
fn each_drawn_body_comes_with_the_state_its_view_drew_from() {
    let (s, sheet, ..) = two_assembled_one_apart();
    let placed = s.world_state().unwrap();
    let from_design: Vec<bool> = built(&s, sheet).bodies_drawn().map(|(state, _)| Arc::ptr_eq(state, &placed)).collect();
    // Two cubes in each of the three views.
    assert_eq!((from_design.len(), from_design.iter().filter(|design| **design).count()), (6, 4));
}

#[test]
fn manual_centre_mark_is_shared_by_one_shot_and_cached_scenes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 52, "base": [40, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"], "name": "Hole"}),
    );
    let state = s.model.state();
    let mesh = state.body("Block").unwrap().mesh();
    let centre = cad_values::Vec3::new(40.0, 0.0, 10.0);
    let edge = mesh.edges.iter().position(|line| !line.is_empty() && line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6)).unwrap();
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let added =
        run(&mut s, "drawing.center_mark.add", json!({"view": ids::encode(front), "edge": {"body": "Block", "index": edge}, "overshoot_mm": 2.0}));
    let mark = added["mark"].as_str().unwrap().to_owned();
    let mark_id = ids::decode(&mark).unwrap();
    let group = |scene: &Scene| scene.groups.iter().find(|g| g.kind == ObjectKind::CentreMark && g.object == mark_id).unwrap().clone();
    let once = built(&s, sheet).scene;
    let cached = settled(&mut s, sheet).scene;
    assert_eq!(group(&once), group(&cached));
    let original = group(&once);
    let folder = crate::tests::Folder::new("manual-centre-mark");
    let path = folder.path("mark.solidcraft");
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "file.save", json!({"path":path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path":path}));
    run(&mut reopened, "drawing.open", json!({"drawing":drawing}));
    assert_eq!(run(&mut reopened, "drawing.center_mark.inspect", json!({"mark":mark}))["status"], "ok");
    assert_eq!(group(&settled(&mut reopened, sheet).scene), original);
    assert_eq!(original.items.len(), 2);
    for item in &original.items {
        let Item::Stroke { path, pattern, .. } = item else { panic!("expected a stroke") };
        assert!((path[0].length() - 10.0).abs() < 1e-6);
        let pattern = pattern.as_ref().unwrap();
        let middle = (pattern.phase_mm + path[0].length() / 2.0).rem_euclid(pattern.lengths_mm.iter().sum());
        assert!((middle - 3.0).abs() < 1e-6);
    }
    let exported = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert!(exported["svg"].as_str().unwrap().contains("stroke-dasharray="));
    let drawing_id = ids::encode(s.open_drawing.unwrap());
    let item = json!({"type":"drawing", "drawing":drawing_id, "object":mark});
    assert_eq!(run(&mut s, "select.set", json!({"items":[item]}))["selected"], 1);
    let removed = run(&mut s, "selection.delete", json!({"items":[item]}));
    assert_eq!(removed["centre_marks"], json!([mark]));
    assert!(s.execute("drawing.center_mark.inspect", &json!({"mark":mark})).is_err());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "drawing.center_mark.inspect", json!({"mark":mark}))["status"], "ok");
    run(&mut s, "drawing.center_mark.edit", json!({"mark": mark, "overshoot_mm": 4.0}));
    let edited = extract(&mut s, sheet).unwrap().scene;
    for item in &group(&edited).items {
        let Item::Stroke { path, .. } = item else { panic!("expected a stroke") };
        assert!((path[0].length() - 14.0).abs() < 1e-6);
    }
    assert_eq!(group(&built(&s, sheet).scene), group(&edited));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(group(&extract(&mut s, sheet).unwrap().scene), original);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [200.0, 150.0]}, "scale": "1:1"}}));
    let moved = settled(&mut s, sheet).scene;
    assert_eq!(group(&built(&s, sheet).scene), group(&moved));
    let (old_lo, old_hi, _) = reach(&original);
    let (new_lo, new_hi, _) = reach(&group(&moved));
    let old_centre = (old_lo + old_hi) * 0.5;
    let new_centre = (new_lo + new_hi) * 0.5;
    let expected = Vec2::new(200.0, 150.0) + (old_centre - Vec2::new(150.0, 150.0)) * 2.0;
    assert!(new_centre.dist(expected) < 1e-6);
    for item in &group(&moved).items {
        let Item::Stroke { path, .. } = item else { panic!("expected a stroke") };
        assert!((path[0].length() - 16.0).abs() < 1e-6);
    }
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(run(&mut s, "drawing.center_mark.inspect", json!({"mark": mark}))["status"], "lost");
    let lost = settled(&mut s, sheet);
    assert!(!lost.scene.groups.iter().any(|g| g.kind == ObjectKind::CentreMark && g.object == mark_id));
    assert!(lost.annotation_failures.iter().any(|failure| failure.object == mark_id && !failure.reason.is_empty()));
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(group(&built(&s, sheet).scene), group(&settled(&mut s, sheet).scene));
}

#[test]
fn manual_centre_line_tracks_view_scale_and_cached_scene() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let added = run(
        &mut s,
        "drawing.center_line.add",
        json!({
            "view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0
        }),
    );
    let line = added["line"].as_str().unwrap().to_owned();
    let line_id = ids::decode(&line).unwrap();
    let group = |scene: &Scene| scene.groups.iter().find(|g| g.kind == ObjectKind::CentreLine && g.object == line_id).unwrap().clone();
    let initial = group(&built(&s, sheet).scene);
    assert_eq!(group(&settled(&mut s, sheet).scene), initial);
    let folder = crate::tests::Folder::new("manual-centre-line");
    let path = folder.path("line.solidcraft");
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "file.save", json!({"path":path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path":path}));
    run(&mut reopened, "drawing.open", json!({"drawing":drawing}));
    assert_eq!(run(&mut reopened, "drawing.center_line.inspect", json!({"line":line}))["status"], "ok");
    assert_eq!(group(&settled(&mut reopened, sheet).scene), initial);
    assert!((reach(&initial).2 - 54.0).abs() < 1e-6);
    let Item::Stroke { pattern, .. } = &initial.items[0] else { panic!("expected stroke") };
    assert!(pattern.is_some());
    let exported = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert!(exported["svg"].as_str().unwrap().contains("stroke-dasharray="));
    run(&mut s, "drawing.center_line.edit", json!({"line": line, "overshoot_mm": 4.0}));
    let edited = group(&extract(&mut s, sheet).unwrap().scene);
    assert!((reach(&edited).2 - 58.0).abs() < 1e-6);
    assert_eq!(group(&built(&s, sheet).scene), edited);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(group(&extract(&mut s, sheet).unwrap().scene), initial);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [200.0, 150.0]}, "scale": "1:1"}}));
    let scaled = group(&settled(&mut s, sheet).scene);
    assert!((reach(&scaled).2 - 104.0).abs() < 1e-6);
    let (old_lo, old_hi, _) = reach(&initial);
    let (new_lo, new_hi, _) = reach(&scaled);
    let old_mid = (old_lo + old_hi) * 0.5;
    let new_mid = (new_lo + new_hi) * 0.5;
    let expected = Vec2::new(200.0, 150.0) + (old_mid - Vec2::new(150.0, 150.0)) * 2.0;
    assert!(new_mid.dist(expected) < 1e-6);
    assert_eq!(group(&built(&s, sheet).scene), scaled);
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert!(reply["objects"].as_array().unwrap().iter().any(|object| object["object"] == line && object["kind"] == "centre_line"));
    let drawing = ids::encode(s.open_drawing.unwrap());
    let item = json!({"type":"drawing", "drawing": drawing, "object": line});
    assert_eq!(run(&mut s, "select.set", json!({"items":[item]}))["selected"], 1);
    let removed = run(&mut s, "selection.delete", json!({"items":[item]}));
    assert_eq!(removed["centre_lines"], json!([line]));
    assert!(s.execute("drawing.center_line.inspect", &json!({"line":line})).is_err());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "drawing.center_line.inspect", json!({"line":line}))["status"], "ok");
    let view_item = json!({"type":"drawing", "drawing": drawing, "object": ids::encode(front)});
    let removed = run(&mut s, "selection.delete", json!({"items":[view_item], "contents":"delete"}));
    assert_eq!(removed["centre_lines"], json!([line]));
    assert!(s.execute("drawing.center_line.inspect", &json!({"line":line})).is_err());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "drawing.center_line.inspect", json!({"line":line}))["status"], "ok");
}

/// A centre line between the sides of a window cut through the block (#32487) runs midway between
/// them on paper, 2 mm past each end. Made wider, the window's line moves to its new middle in the
/// next build, with no edit to the line. With the window gone its edges are lost: nothing is drawn,
/// the sheet says why, the line is kept, and undo brings it back.
#[test]
fn a_centre_line_between_edges_follows_a_model_change() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    let window = json!({"length": 24, "width": 52, "height": 10, "corner": [40, -1, 5], "operation": "cut", "targets": ["Block"], "name": "Window"});
    run(&mut s, "solid.box", window);
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let sides = json!({"view": ids::encode(front), "a": [40, 0, 10], "b": [64, 0, 10], "overshoot_mm": 2.0});
    let added = run(&mut s, "drawing.center_line.between", sides);
    assert_eq!(added["status"], "ok", "{added}");
    let line = added["line"].clone();
    let line_id = ids::decode(line.as_str().unwrap()).unwrap();
    let group = |scene: &Scene| scene.groups.iter().find(|g| g.kind == ObjectKind::CentreLine && g.object == line_id).cloned();
    // On paper (1:2 about the block's middle at (150, 150)) the window's sides are x = 145 and 157.
    let drawn = group(&settled(&mut s, sheet).scene).expect("the line is drawn");
    let (lo, hi, length) = reach(&drawn);
    assert!((lo.x - 151.0).abs() < 1e-6 && (hi.x - 151.0).abs() < 1e-6, "midway between the sides: {lo:?} {hi:?}");
    assert!((length - 9.0).abs() < 1e-6, "the window's 5 mm on paper and 2 mm past each end: {length}");

    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let params = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let width = params["parameters"].as_array().unwrap().iter().find(|p| p["value"].as_f64() == Some(24.0)).unwrap()["name"].clone();
    run(&mut s, "parameters.change", json!({"name": width, "expression": "30 mm"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let wider = group(&settled(&mut s, sheet).scene).expect("still drawn");
    let (lo, hi, length) = reach(&wider);
    assert!((lo.x - 152.5).abs() < 1e-6 && (hi.x - 152.5).abs() < 1e-6, "the window's new middle: {lo:?} {hi:?}");
    assert!((length - 9.0).abs() < 1e-6, "{length}");
    assert_eq!(group(&built(&s, sheet).scene), Some(wider), "the provider and a one-shot build agree");

    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Window"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let lost = run(&mut s, "drawing.center_line.inspect", json!({"line": line}));
    assert_eq!(lost["status"], "lost", "{lost}");
    assert!(lost["why"].as_str().is_some_and(|why| why.contains("no longer exists")), "{lost}");
    let shown = settled(&mut s, sheet);
    assert_eq!(group(&shown.scene), None);
    assert!(shown.annotation_failures.iter().any(|failure| failure.object == line_id && !failure.reason.is_empty()));
    assert!(s.drawing("test").unwrap().centre_line(line_id).is_some(), "the line is kept");
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(run(&mut s, "drawing.center_line.inspect", json!({"line": line}))["status"], "ok");
}

/// A centre mark or line with no ends of their own draws item for item as before ends could differ:
/// the cross's strokes run from -x to +x and from -y to +y, each arm radius + overshoot from the
/// centre, and the same records with every end saved at the shared length draw the same bytes. One
/// arm dragged out reaches its own length on paper, kept when the view is rescaled, and a line's end
/// does the same. The sheet's centre ends are where the strokes end, in the records' order.
#[test]
fn a_centre_mark_or_line_with_no_own_ends_draws_as_before_and_one_end_reaches_its_own_length() {
    use solidcraft_kernel::api::record::Seg2;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 52, "base": [40, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"], "name": "Hole"}),
    );
    let state = s.model.state();
    let mesh = state.body("Block").unwrap().mesh();
    let centre = cad_values::Vec3::new(40.0, 0.0, 10.0);
    let edge = mesh.edges.iter().position(|line| !line.is_empty() && line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6)).unwrap();
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let mark = run(
        &mut s,
        "drawing.center_mark.add",
        json!({"view": ids::encode(front), "edge": {"body": "Block", "index": edge}, "overshoot_mm": 2.0}),
    )["mark"]
        .clone();
    let line =
        run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}))["line"]
            .clone();
    let (mark_id, line_id) = (ids::decode(mark.as_str().unwrap()).unwrap(), ids::decode(line.as_str().unwrap()).unwrap());
    let lines = |group: &Group| -> Vec<(Vec2, Vec2)> {
        group
            .items
            .iter()
            .map(|item| match item {
                Item::Stroke { path, .. } => match path.as_slice() {
                    [Seg2::Line { a, b }] => (*a, *b),
                    other => panic!("one straight piece: {other:?}"),
                },
                other => panic!("a stroke: {other:?}"),
            })
            .collect()
    };
    let ends = |view: &SheetView, id: u64| {
        view.centres.iter().find(|state| state.object == id).unwrap_or_else(|| panic!("{id}: {:?}", view.centres)).ends.clone()
    };
    let near = |a: Vec2, b: Vec2| a.dist(b) < 1e-9;

    let before = settled(&mut s, sheet);
    let plain_mark = group_of(&before.scene, mark_id).clone();
    let plain_line = group_of(&before.scene, line_id).clone();
    // Today's cross: about the hole's centre on paper (r 3 at 1:2), each arm 3 + 2 long.
    let (lo, hi, _) = reach(&plain_mark);
    let c = (lo + hi) * 0.5;
    let today = [(c - Vec2::new(5.0, 0.0), c + Vec2::new(5.0, 0.0)), (c - Vec2::new(0.0, 5.0), c + Vec2::new(0.0, 5.0))];
    let drawn = lines(&plain_mark);
    assert!(drawn.len() == 2 && drawn.iter().zip(today).all(|(&(a, b), (x, y))| near(a, x) && near(b, y)), "{drawn:?}");
    let mark_ends = ends(&before, mark_id);
    assert_eq!(mark_ends.iter().map(|end| end.key).collect::<Vec<_>>(), ["+x", "+y", "-x", "-y"]);
    let at = |ends: &[CentreEnd], key: &str| ends.iter().find(|end| end.key == key).unwrap().end_mm;
    assert!(near(at(&mark_ends, "+x"), today[0].1) && near(at(&mark_ends, "-x"), today[0].0), "{mark_ends:?}");
    assert!(near(at(&mark_ends, "+y"), today[1].1) && near(at(&mark_ends, "-y"), today[1].0), "{mark_ends:?}");
    let line_ends = ends(&before, line_id);
    assert_eq!(line_ends.iter().map(|end| end.key).collect::<Vec<_>>(), ["a", "b"]);
    let drawn_line = lines(&plain_line);
    let [(a, b)] = drawn_line.as_slice() else { panic!("one line: {drawn_line:?}") };
    let (a, b) = (*a, *b);
    assert!(near(at(&line_ends, "a"), a) && near(at(&line_ends, "b"), b) && near(line_ends[0].from_mm, b), "{line_ends:?}");

    // The same records with every end saved as its own, all at the shared 2 mm: the same drawing.
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    let index = drawing.centre_mark_index(mark_id).unwrap();
    Arc::make_mut(&mut drawing.centre_marks[index]).end_overshoot_mm = Some([2.0; 4]);
    let index = drawing.centre_line_index(line_id).unwrap();
    Arc::make_mut(&mut drawing.centre_lines[index]).end_overshoot_mm = Some([2.0; 2]);
    s.doc_mut().put_drawing(Arc::new(drawing));
    let even = settled(&mut s, sheet);
    assert_eq!(group_of(&even.scene, mark_id), &plain_mark, "item for item");
    assert_eq!(group_of(&even.scene, line_id), &plain_line, "item for item");
    assert_eq!(bytes(&even.scene), bytes(&before.scene));

    // From those records, +x dragged to 9 mm past the rim: 3 + 9 from the centre, the other arms 3 + 2.
    run(&mut s, "drawing.center_mark.edit", json!({"mark": mark, "overshoot_mm": 9.0, "end": "+x"}));
    run(&mut s, "drawing.center_line.edit", json!({"line": line, "overshoot_mm": 7.0, "end": "b"}));
    let dragged = settled(&mut s, sheet);
    let (lo, hi, _) = reach(group_of(&dragged.scene, mark_id));
    let arms = [hi.x - c.x, hi.y - c.y, c.x - lo.x, c.y - lo.y];
    assert!(arms.iter().zip([12.0, 5.0, 5.0, 5.0]).all(|(arm, want)| (arm - want).abs() < 1e-9), "{arms:?}");
    let moved = ends(&dragged, mark_id);
    assert!(near(at(&moved, "+x"), c + Vec2::new(12.0, 0.0)) && near(at(&moved, "-x"), c - Vec2::new(5.0, 0.0)), "{moved:?}");
    // The mark's middle stays the hole's, whatever its arms: the line has none.
    assert!(matches!(dragged.mark_middles.as_slice(), [middle] if near(*middle, c)), "{:?}", dragged.mark_middles);
    // The line from (125, 145) to (175, 145): 2 mm past a, 7 mm past b.
    let (lo, hi, _) = reach(group_of(&dragged.scene, line_id));
    assert!((lo.x - 123.0).abs() < 1e-9 && (hi.x - 182.0).abs() < 1e-9, "{lo:?} {hi:?}");
    assert_eq!(bytes(&built(&s, sheet).scene), bytes(&dragged.scene));
    assert_eq!(built(&s, sheet).centres, dragged.centres);

    // At 1:1 the hole is 6 mm on paper and the arms keep their paper lengths: 6 + 9, and 6 + 2.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
    let scaled = settled(&mut s, sheet);
    let (lo, hi, _) = reach(group_of(&scaled.scene, mark_id));
    let c = Vec2::new(lo.x + 8.0, lo.y + 8.0);
    assert!((hi.x - c.x - 15.0).abs() < 1e-9 && (hi.y - c.y - 8.0).abs() < 1e-9, "{lo:?} {hi:?}");
    assert!(near(at(&ends(&scaled, mark_id), "+x"), c + Vec2::new(15.0, 0.0)));
}

/// A block with a hole seen face on in its front view, and the hole's rim edge, for the centre style
/// tests (#32487): the front view and its sheet, the top view, and the edge's index.
fn holed_block_for_centre_style() -> (Session, u64, [u64; 2], usize) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    let hole = json!({"radius": 6, "height": 52, "base": [40, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"], "name": "Hole"});
    run(&mut s, "solid.cylinder", hole);
    let state = s.model.state();
    let mesh = state.body("Block").unwrap().mesh();
    let centre = cad_values::Vec3::new(40.0, 0.0, 10.0);
    let edge = mesh.edges.iter().position(|line| !line.is_empty() && line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6)).unwrap();
    let (s, sheet, views) = front_and_top_of(s);
    (s, sheet, views, edge)
}

/// A drawing saved before centre styles has none, and draws today's look item for item (#32487): the
/// same sheet, its centre style set on the record to the default's own values, draws the same bytes,
/// manual and automatic marks, automatic side-on lines, a manual line and its break at a dimension
/// alike. Today's look is pinned by the tests above, unedited: each arm 2 mm past the circle, one
/// stroke each way, a 1 mm break each side of a dimension line.
#[test]
fn old_centre_marks_draw_item_for_item_as_before() {
    use solidcraft_doc::drawing::centre_mark::CentreStyle;
    let (mut s, sheet, [front, top], edge) = holed_block_for_centre_style();
    run(&mut s, "drawing.center_mark.add", json!({"view": ids::encode(front), "edge": {"body": "Block", "index": edge}, "overshoot_mm": 2.0}));
    // On the block's right-hand corners, through the top edge's dimension line, where it breaks.
    run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(front), "a": [100, 0, 0], "b": [100, 0, 20], "overshoot_mm": 30.0}));
    for view in [front, top] {
        run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(view), "enabled": true}));
    }
    top_edge(&mut s, front);
    let before = settled(&mut s, sheet);
    assert!(s.drawing("test").unwrap().centre_style.is_none(), "an old drawing has no style of its own");
    let marks = |scene: &Scene| scene.groups.iter().filter(|g| matches!(g.kind, ObjectKind::CentreMark | ObjectKind::CentreLine)).count();
    assert!(marks(&before.scene) >= 3, "a manual mark and line, and the hole's automatic mark: {}", marks(&before.scene));

    let mut drawing = (**s.drawing("test").unwrap()).clone();
    drawing.centre_style = Some(CentreStyle::DEFAULT);
    s.doc_mut().put_drawing(Arc::new(drawing));
    let styled = settled(&mut s, sheet);
    assert_eq!(bytes(&styled.scene), bytes(&before.scene), "the default's values draw what no style draws");
    assert_eq!(styled.centres, before.centres);
    assert_eq!(bytes(&built(&s, sheet).scene), bytes(&before.scene));
}

/// The centre style's extension sets how far automatic marks reach past their circle, and where the
/// tools start a new mark (#32487); a manual mark keeps the overshoot it was made with. A gap draws
/// each mark as four arms, each from past the small cross and the gap out to its end, and the small
/// cross; the sheet's grips stay on the arms' outer ends. Each change is one undo step, and the
/// provider and a one-shot build agree after each.
#[test]
fn the_centre_style_sets_automatic_and_new_manual_extensions() {
    use solidcraft_kernel::api::record::Seg2;
    let (mut s, sheet, [front, _], edge) = holed_block_for_centre_style();
    let mark =
        run(&mut s, "drawing.center_mark.add", json!({"view": ids::encode(front), "edge": {"body": "Block", "index": edge}, "overshoot_mm": 2.0}));
    let mark_id = ids::decode(mark["mark"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    let automatic = |scene: &Scene| automatic_scene_groups(scene, front).into_iter().next().unwrap();
    // Each mark's width across: twice the arm's reach from the centre. The hole is r 3 on paper (1:2).
    let across = |group: &Group| {
        let (lo, hi, _) = reach(group);
        hi.x - lo.x
    };
    let plain = settled(&mut s, sheet);
    for group in [automatic(&plain.scene), group_of(&plain.scene, mark_id).clone()] {
        assert!((across(&group) - 10.0).abs() < 1e-9, "3 + 2 each way: {group:?}");
    }

    let steps = s.undo.len();
    let reply = run(&mut s, "drawing.center_style.set", json!({"extension_mm": 5.0}));
    assert_eq!((reply["changed"].clone(), reply["own"].clone(), s.undo.len()), (json!(["extension_mm"]), json!(true), steps + 1), "{reply}");
    let longer = settled(&mut s, sheet);
    assert!((across(&automatic(&longer.scene)) - 16.0).abs() < 1e-9, "automatic: 3 + 5 each way");
    assert!((across(group_of(&longer.scene, mark_id)) - 10.0).abs() < 1e-9, "the manual mark keeps its 2 mm");
    assert_eq!(bytes(&built(&s, sheet).scene), bytes(&longer.scene));

    run(&mut s, "drawing.center_style.set", json!({"gap_mm": 1.0, "mark_mm": 2.0}));
    let gapped = settled(&mut s, sheet);
    let manual = group_of(&gapped.scene, mark_id).clone();
    let strokes: Vec<(Vec2, Vec2)> = manual
        .items
        .iter()
        .map(|item| match item {
            Item::Stroke { path, .. } => match path.as_slice() {
                [Seg2::Line { a, b }] => (*a, *b),
                other => panic!("one straight piece: {other:?}"),
            },
            other => panic!("a stroke: {other:?}"),
        })
        .collect();
    assert_eq!(strokes.len(), 6, "four arms and the small cross: {strokes:?}");
    let (lo, hi, _) = reach(&manual);
    let c = (lo + hi) * 0.5;
    let near = |a: Vec2, b: Vec2| a.dist(b) < 1e-9;
    // +x first: from 1 + 1 out (half the mark, then the gap) to 3 + 2; the small cross 2 across.
    assert!(near(strokes[0].0, c + Vec2::new(2.0, 0.0)) && near(strokes[0].1, c + Vec2::new(5.0, 0.0)), "{strokes:?}");
    assert!(near(strokes[4].0, c - Vec2::new(1.0, 0.0)) && near(strokes[4].1, c + Vec2::new(1.0, 0.0)), "{strokes:?}");
    let ends = &gapped.centres.iter().find(|state| state.object == mark_id).unwrap().ends;
    assert_eq!(ends.iter().map(|end| end.key).collect::<Vec<_>>(), ["+x", "+y", "-x", "-y"]);
    assert!(near(ends[0].end_mm, c + Vec2::new(5.0, 0.0)) && near(ends[2].end_mm, c - Vec2::new(5.0, 0.0)), "{ends:?}");
    assert_eq!(automatic(&gapped.scene).items.len(), 6, "automatic marks take the gap too");
    assert!((across(&automatic(&gapped.scene)) - 16.0).abs() < 1e-9);
    assert_eq!(bytes(&built(&s, sheet).scene), bytes(&gapped.scene));

    run(&mut s, "edit.undo", json!({}));
    let undone = settled(&mut s, sheet);
    assert_eq!(bytes(&undone.scene), bytes(&longer.scene), "undo takes the gap back in one step");
}
/// A block with a post on it seen from the front, and a centre line up the post at x = 50 running
/// 30 mm past each end, for the break tests (#32487): the sheet, the front view and the line.
fn post_with_centre_line() -> (Session, u64, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"}));
    run(&mut s, "solid.box", json!({"corner":[50,0,0],"length":10,"width":10,"height":20,"body_name":"Post","operation":"new"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let line = run(&mut s, "drawing.center_line.add", json!({"view":ids::encode(front),"a":[50,0,0],"b":[50,0,20],"overshoot_mm":30.0}));
    let line = ids::decode(line["line"].as_str().unwrap()).unwrap();
    (s, sheet, front, line)
}

/// Where each piece of a centre line runs up the sheet: its first and last y.
fn pieces_along_y(group: &Group) -> Vec<(f64, f64)> {
    group
        .items
        .iter()
        .map(|item| {
            let Item::Stroke { path, .. } = item else { panic!("expected stroke") };
            (path[0].start().y, path[0].end().y)
        })
        .collect()
}

/// A centre line breaks where it crosses a dimension's line by the drawing's centre style's break
/// (#32487). The dimension line is at y = 165: 3 mm each side leaves [115, 162] and [168, 185],
/// where the default 1 mm leaves [115, 164] and [166, 185]
/// (`centre_line_gaps_follow_dimension_edits_and_survive_svg_export` pins that). The export draws
/// the new pieces, the provider and a one-shot build agree, and the grips don't move: they are read
/// before the cut. Undo takes the break back.
#[test]
fn the_centre_style_sets_the_break_where_a_centre_line_crosses_a_dimension() {
    let (mut s, sheet, front, line) = post_with_centre_line();
    let dimension = top_edge(&mut s, front);
    run(&mut s, "drawing.dimension.edit", json!({"dimension":ids::encode(dimension),"set":{"text":{"at":[20.0,0.0]},"override_text":"1"}}));
    let near = |got: Vec<(f64, f64)>, want: [(f64, f64); 2]| {
        got.len() == 2 && got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() < 1e-9 && (g.1 - w.1).abs() < 1e-9)
    };
    let default = settled(&mut s, sheet);
    let pieces = pieces_along_y(group_of(&default.scene, line));
    assert!(near(pieces.clone(), [(115.0, 164.0), (166.0, 185.0)]), "{pieces:?}");

    let reply = run(&mut s, "drawing.center_style.set", json!({"break_mm": 3.0}));
    assert_eq!(reply["changed"], json!(["break_mm"]), "{reply}");
    let wider = settled(&mut s, sheet);
    let cut = group_of(&wider.scene, line);
    let pieces = pieces_along_y(cut);
    assert!(near(pieces.clone(), [(115.0, 162.0), (168.0, 185.0)]), "{pieces:?}");
    assert_eq!(bytes(&wider.scene), bytes(&built(&s, sheet).scene));
    assert_eq!(wider.centres, default.centres, "the grips stay on the line's ends");

    // The A3 sheet is 297 mm high, and SVG reverses the paper y axis.
    let svg = run(&mut s, "drawing.export", json!({"sheet":ids::encode(sheet)}));
    let svg = svg["svg"].as_str().unwrap();
    let marker = format!("<g data-object=\"{line}\" data-kind=\"centre_line\">");
    let xml = svg.split_once(&marker).unwrap().1.split_once("</g>").unwrap().0;
    let Item::Stroke { path, .. } = &cut.items[0] else { panic!("expected stroke") };
    let x = path[0].start().x;
    for d in [format!("M{x} 182L{x} 135"), format!("M{x} 129L{x} 112")] {
        assert!(xml.contains(&format!("d=\"{d}\"")), "{d}: {xml}");
    }

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&default.scene), "undo takes the break back");
}

/// A centre line that crosses no dimension draws exactly as before whatever the break (#32487): one
/// stroke from end to end, and the whole sheet the same bytes with the break at 4 mm as at the
/// default.
#[test]
fn a_centre_line_that_crosses_no_dimension_draws_as_before_whatever_the_break() {
    let (mut s, sheet, _, line) = post_with_centre_line();
    let before = settled(&mut s, sheet);
    let pieces = pieces_along_y(group_of(&before.scene, line));
    assert_eq!(pieces.len(), 1, "one stroke: {pieces:?}");
    run(&mut s, "drawing.center_style.set", json!({"break_mm": 4.0}));
    let after = settled(&mut s, sheet);
    assert_eq!(bytes(&after.scene), bytes(&before.scene));
    assert_eq!(bytes(&built(&s, sheet).scene), bytes(&before.scene));
}

/// Whether `got`'s pieces run as `want`'s, each end within 1e-7 mm.
fn same_pieces(got: &[(f64, f64)], want: &[(f64, f64)]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() < 1e-7 && (g.1 - w.1).abs() < 1e-7)
}

/// The lowest and highest y of a text box on the front view of [`post_with_centre_line`], on the
/// sheet: the view is centred at (150, 150).
fn sheet_span(corners: &[Vec2; 4]) -> (f64, f64) {
    corners.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), p| (low.min(p.y + 150.0), high.max(p.y + 150.0)))
}

/// The centre style can break a centre line at a dimension's text only (#32487). The top edge's
/// dimension text sits on the post's centre line: with text only it breaks the line 1 mm each side
/// of the text, and the dimension line under it, at y = 165, no longer does. Moved off the line, the
/// text leaves the line whole. Back to text and lines, today's default, the dimension line breaks it
/// again as `centre_line_gaps_follow_dimension_edits_and_survive_svg_export` pins. The reply names
/// each change, and the provider and a one-shot build agree.
#[test]
fn text_only_breaks_keep_centre_lines_through_dimension_lines() {
    let (mut s, sheet, front, line) = post_with_centre_line();
    let dimension = top_edge(&mut s, front);
    let reply = run(&mut s, "drawing.center_style.set", json!({"breaks": "text"}));
    assert_eq!((reply["changed"].clone(), reply["style"]["breaks"].clone()), (json!(["breaks"]), json!("text")), "{reply}");
    let over = settled(&mut s, sheet);
    let (low, high) = sheet_span(&s.drawing_scenes.dimensions[&dimension].drawn.layout.text_boxes[0]);
    let pieces = pieces_along_y(group_of(&over.scene, line));
    assert!(same_pieces(&pieces, &[(115.0, low - 1.0), (high + 1.0, 185.0)]), "only its text breaks it: {pieces:?}");
    assert_eq!(bytes(&over.scene), bytes(&built(&s, sheet).scene));

    run(&mut s, "drawing.dimension.edit", json!({"dimension":ids::encode(dimension),"set":{"text":{"at":[20.0,0.0]},"override_text":"1"}}));
    let beside = settled(&mut s, sheet);
    let pieces = pieces_along_y(group_of(&beside.scene, line));
    assert!(same_pieces(&pieces, &[(115.0, 185.0)]), "the dimension line leaves it whole: {pieces:?}");
    assert_eq!(bytes(&beside.scene), bytes(&built(&s, sheet).scene));

    let back = run(&mut s, "drawing.center_style.set", json!({"breaks": "text_and_lines"}));
    assert_eq!((back["changed"].clone(), back["own"].clone()), (json!(["breaks"]), json!(false)), "{back}");
    let pieces = pieces_along_y(group_of(&settled(&mut s, sheet).scene, line));
    assert!(same_pieces(&pieces, &[(115.0, 164.0), (166.0, 185.0)]), "today's breaks: {pieces:?}");
}

/// The centre style can break centre lines at notes, balloons and GD&T boxes too (#32487), off by
/// default as before. Up the post's centre line sit a datum box from y = 120 to 127, a note on the
/// sheet at y = 135 and a note on the front view at y = 175: the line runs whole through all three
/// until the style asks, then breaks 1 mm each side of each. The provider and a one-shot build agree,
/// and undo makes the line whole again.
#[test]
fn note_text_breaks_a_centre_line_when_asked() {
    let (mut s, sheet, front, line) = post_with_centre_line();
    // A datum box's `at` is the middle of its lower side; the box is 7 mm high at 3.5 mm lettering.
    run(&mut s, "drawing.gdt.datum.add", json!({"view": ids::encode(front), "controls": {"edge": [20, 0, 20]}, "at": [0, -30]}));
    run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": [150, 135], "content": "SHEET"}));
    let note = id_in(run(&mut s, "drawing.note.add", json!({"anchor": {"view": ids::encode(front)}, "at": [0, 25], "content": "NOTE"})), "note");
    let whole = settled(&mut s, sheet);
    let pieces = pieces_along_y(group_of(&whole.scene, line));
    assert!(same_pieces(&pieces, &[(115.0, 185.0)]), "off by default: {pieces:?}");

    let reply = run(&mut s, "drawing.center_style.set", json!({"break_at_text": true}));
    assert_eq!((reply["changed"].clone(), reply["style"]["break_at_text"].clone()), (json!(["break_at_text"]), json!(true)), "{reply}");
    let broken = settled(&mut s, sheet);
    let (low, high) = sheet_span(&s.drawing_scenes.dimensions[&note].drawn.layout.text_boxes[0]);
    let pieces = pieces_along_y(group_of(&broken.scene, line));
    assert_eq!(pieces.len(), 4, "{pieces:?}");
    assert!(same_pieces(&pieces[..1], &[(115.0, 119.0)]) && (pieces[1].0 - 128.0).abs() < 1e-7, "the datum box: {pieces:?}");
    assert!(pieces[1].1 < 135.0 && pieces[2].0 > 135.0, "the sheet's note: {pieces:?}");
    assert!(same_pieces(&pieces[2..], &[(pieces[2].0, low - 1.0), (high + 1.0, 185.0)]), "the view's note: {pieces:?}");
    assert_eq!(bytes(&broken.scene), bytes(&built(&s, sheet).scene));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&whole.scene), "undo makes it whole");
}

/// Breaking at text takes every annotation that carries it (#32487): a view's label, a placed
/// symbol's text and a revision tag too. Up the post's centre line sit the top view's label, moved to
/// y = 125, a symbol's text on the front view at y = 150 (drawn from the view's centre), and a
/// revision tag's letter at y = 175: the line runs whole until the style asks, then breaks round
/// each of the three. The provider and a one-shot build agree.
#[test]
fn every_text_breaks_a_centre_line_when_asked() {
    let (mut s, sheet, front, line) = post_with_centre_line();
    let top = s.drawing("test").unwrap().views.iter().map(|view| view.id).find(|id| *id != front).unwrap();
    // Placed apart from its projection place, the top view has a label; at an offset it sits there.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"place": {"at": [150.0, 80.0]}}}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"label": {"offset": [0.0, 45.0]}}}));
    // Its text reaches across x = 150 whichever way it is aligned; its line is no obstacle.
    let pieces = json!([
        {"stroke": {"path": [{"type": "line", "a": [-5, -4], "b": [10, -4]}], "line": "visible"}},
        {"text": {"at": [-5, 0], "content": [{"text": "SYMBOL"}]}}
    ]);
    let symbol = run(&mut s, "drawing.symbol.define", json!({"name": "Mark", "pieces": pieces}))["symbol"].clone();
    let anchor = json!({"edge": {"view": ids::encode(front), "edge": [20, 0, 20]}});
    run(&mut s, "drawing.symbol.place", json!({"symbol": symbol, "anchor": anchor, "at": [0, 0]}));
    let row = run(&mut s, "drawing.revision.add", json!({"set": {"revision": "B"}}))["row"].clone();
    run(&mut s, "drawing.revision.tag.add", json!({"row": row, "sheet": ids::encode(sheet), "at": [150.0, 175.0]}));
    let whole = settled(&mut s, sheet);
    let pieces = pieces_along_y(group_of(&whole.scene, line));
    assert!(same_pieces(&pieces, &[(115.0, 185.0)]), "off by default: {pieces:?}");

    run(&mut s, "drawing.center_style.set", json!({"break_at_text": true}));
    let broken = settled(&mut s, sheet);
    let pieces = pieces_along_y(group_of(&broken.scene, line));
    assert_eq!(pieces.len(), 4, "{pieces:?}");
    assert!((pieces[0].0 - 115.0).abs() < 1e-7 && (pieces[3].1 - 185.0).abs() < 1e-7, "{pieces:?}");
    for (gap, (what, y)) in [("the view's label", 125.0), ("the symbol's text", 150.0), ("the revision tag", 175.0)].into_iter().enumerate() {
        assert!(pieces[gap].1 < y && pieces[gap + 1].0 > y, "{what} at y = {y}: {pieces:?}");
    }
    assert_eq!(bytes(&broken.scene), bytes(&built(&s, sheet).scene));
}

/// Breaking at text takes a detail's and a section's letters on their parent too (#32487). A section
/// cut across the front view at z = 18 (paper y = 154), its arrows down, puts its first letter under
/// the arrow on the post's centre line, its top 5 mm below the cut at y = 149. A detail circle on the
/// top edge (paper y = 155) puts its letter up and to the right of it, the gap's point 5 mm from its
/// centre at 45 degrees on the centre line, at y = 155 + 5 / sqrt 2. The line runs whole until the
/// style asks, then breaks round each letter. The provider and a one-shot build agree.
#[test]
fn detail_and_section_letters_break_a_centre_line_when_asked() {
    let (mut s, sheet, front, line) = post_with_centre_line();
    let cut = json!({"kind": "full", "points": [[50.0, 18.0], [110.0, 18.0]], "arrows": "right"});
    run(&mut s, "drawing.view.section", json!({"parent": ids::encode(front), "line": cut, "place": {"at": [300.0, 60.0]}}));
    // A 6 mm circle is 3 mm on the 1:2 front; its letter's gap point is 2 mm past it.
    let x = 50.0 - 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let region = json!({"circle": {"centre": [x, 20.0], "radius": 6.0}});
    run(&mut s, "drawing.view.detail", json!({"parent": ids::encode(front), "boundary": region, "place": {"at": [300.0, 110.0]}}));
    let whole = settled(&mut s, sheet);
    let pieces = pieces_along_y(group_of(&whole.scene, line));
    assert!(same_pieces(&pieces, &[(115.0, 185.0)]), "off by default: {pieces:?}");
    assert_eq!(bytes(&whole.scene), bytes(&built(&s, sheet).scene));

    run(&mut s, "drawing.center_style.set", json!({"break_at_text": true}));
    let broken = settled(&mut s, sheet);
    let pieces = pieces_along_y(group_of(&broken.scene, line));
    assert_eq!(pieces.len(), 3, "{pieces:?}");
    assert!((pieces[0].0 - 115.0).abs() < 1e-7 && (pieces[2].1 - 185.0).abs() < 1e-7, "{pieces:?}");
    let detail = 155.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    for (gap, (what, y)) in [("the section's letter", 149.0), ("the detail's letter", detail)].into_iter().enumerate() {
        assert!(pieces[gap].1 < y && pieces[gap + 1].0 > y, "{what} at y = {y}: {pieces:?}");
    }
    assert_eq!(bytes(&broken.scene), bytes(&built(&s, sheet).scene));
}

/// A dimension never breaks the centre annotation it measures (#32487): a distance from the post's
/// centre line to the block's corner, its text moved onto the line at y = 170, leaves the line
/// whole. The top edge's dimension still breaks it where its line crosses at y = 165, by the
/// default 1 mm, and the provider and a one-shot build agree.
#[test]
fn a_dimension_does_not_break_the_centre_line_it_measures() {
    let (mut s, sheet, front, line) = post_with_centre_line();
    let kind = json!({"centres": {"a": {"line": ids::encode(line)}, "b": {"point": [0, 0, 20]}}});
    let own = run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": kind}));
    assert_eq!(own["status"], "ok", "{own}");
    run(&mut s, "drawing.dimension.edit", json!({"dimension": own["dimension"], "set": {"text": {"at": [0.0, 20.0]}}}));
    let near = |got: &[(f64, f64)], want: &[(f64, f64)]| {
        got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() < 1e-9 && (g.1 - w.1).abs() < 1e-9)
    };
    let pieces = pieces_along_y(group_of(&settled(&mut s, sheet).scene, line));
    assert!(near(&pieces, &[(115.0, 185.0)]), "its own text leaves it whole: {pieces:?}");

    let other = top_edge(&mut s, front);
    run(&mut s, "drawing.dimension.edit", json!({"dimension": ids::encode(other), "set": {"text": {"at": [20.0, 0.0]}, "override_text": "1"}}));
    let crossed = settled(&mut s, sheet);
    let pieces = pieces_along_y(group_of(&crossed.scene, line));
    assert!(near(&pieces, &[(115.0, 164.0), (166.0, 185.0)]), "only the other dimension breaks it: {pieces:?}");
    assert_eq!(bytes(&crossed.scene), bytes(&built(&s, sheet).scene));
}
/// A dimension square to a centre line uses the line as its extension line there (#32487): while the
/// line runs past the dimension line, the dimension draws no extension line of its own up it. With
/// the line's overshoot cut to 2 mm the dimension line lies past it, and its extension line starts a
/// gap past the line's new end. The provider reads it again on the line's edit alone, as a one-shot
/// build draws it.
#[test]
fn a_dimension_square_to_a_centre_line_starts_its_extension_line_past_the_line() {
    let (mut s, sheet, front, line) = post_with_centre_line();
    let kind = json!({"centres": {"a": {"line": ids::encode(line)}, "b": {"point": [0, 0, 20]}}});
    let own = run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": kind}));
    let dimension = ids::decode(own["dimension"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.dimension.edit", json!({"dimension": own["dimension"], "set": {"text": {"at": [0.0, 20.0]}}}));
    // The strokes of the dimension that run up the sheet at the line's x.
    let up_the_line = |view: &SheetView| {
        let Item::Stroke { path, .. } = &group_of(&view.scene, line).items[0] else { panic!("expected stroke") };
        let x = path[0].start().x;
        let strokes = group_of(&view.scene, dimension).items.iter().filter_map(|item| match item {
            Item::Stroke { path, .. } => Some((path[0].start(), path[path.len() - 1].end())),
            _ => None,
        });
        strokes.filter(|(a, b)| (a.x - x).abs() < 1e-6 && (b.x - x).abs() < 1e-6 && (a.y - b.y).abs() > 1e-6).collect::<Vec<_>>()
    };
    let long = settled(&mut s, sheet);
    assert_eq!(up_the_line(&long), Vec::new(), "the line serves as the extension line");

    run(&mut s, "drawing.center_line.edit", json!({"line": ids::encode(line), "overshoot_mm": 2.0}));
    let short = settled(&mut s, sheet);
    let ends = pieces_along_y(group_of(&short.scene, line));
    let top = ends.iter().flat_map(|(a, b)| [*a, *b]).fold(f64::MIN, f64::max);
    let extension = up_the_line(&short);
    assert_eq!(extension.len(), 1, "an extension line past the shorter line: {extension:?}");
    let start = extension[0].0.y.min(extension[0].1.y);
    assert!((start - (top + crate::drawing_dimension_paper::GAP_MM)).abs() < 1e-6, "a gap past the line's end at {top}: {extension:?}");
    assert_eq!(bytes(&short.scene), bytes(&built(&s, sheet).scene));
}
/// A dimension on a centre annotation is read again when that annotation changes, and only then
/// (#32487): moving a note on the sheet leaves it as read, while an edit of the centre line it
/// measures reads it again.
#[test]
fn a_dimension_on_a_centre_line_is_read_again_only_when_the_line_changes() {
    let (mut s, sheet, front, line) = post_with_centre_line();
    let kind = json!({"centres": {"a": {"line": ids::encode(line)}, "b": {"point": [0, 0, 20]}}});
    let dimension =
        ids::decode(run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(front), "kind": kind}))["dimension"].as_str().unwrap()).unwrap();
    let note = id_in(run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": [20, 40], "content": "General"})), "note");
    settled(&mut s, sheet);
    let serial = |s: &Session| s.drawing_scenes.dimensions[&dimension].serial;
    let read = serial(&s);

    run(&mut s, "drawing.note.edit", json!({"note": ids::encode(note), "set": {"at": [30, 50]}}));
    settled(&mut s, sheet);
    assert_eq!(serial(&s), read, "a note's move reads nothing");

    run(&mut s, "drawing.center_line.edit", json!({"line": ids::encode(line), "overshoot_mm": 2.0}));
    settled(&mut s, sheet);
    assert_ne!(serial(&s), read, "the line's edit reads it again");
}
/// A note's leader on a centre line is read again as a dimension on it is (#32487): with the line
/// deleted the provider reads the note again and draws no arrowhead to it, and an undo draws it back,
/// each time as a one-shot build draws the sheet.
#[test]
fn a_note_on_a_centre_line_loses_its_leader_on_the_sheet_while_the_line_is_deleted() {
    let (mut s, sheet, front, line) = post_with_centre_line();
    let anchor = json!({"centre": {"view": ids::encode(front), "centre": {"line": ids::encode(line)}}});
    let note = id_in(run(&mut s, "drawing.note.add", json!({"anchor": anchor, "at": [40, 30], "content": "Axis"})), "note");
    // The arrowheads the note's group fills: none once its leader is lost or the note isn't drawn.
    let arrows = |view: &SheetView| {
        let group = view.scene.groups.iter().find(|g| g.object == note);
        group.map_or(0, |g| g.items.iter().filter(|item| matches!(item, Item::Fill { .. })).count())
    };
    let pointed = settled(&mut s, sheet);
    assert_eq!(arrows(&pointed), 1, "one leader, to the line's middle");
    assert_eq!(bytes(&pointed.scene), bytes(&built(&s, sheet).scene));
    let serial = |s: &Session| s.drawing_scenes.dimensions[&note].serial;
    let read = serial(&s);

    run(&mut s, "drawing.center_line.remove", json!({"line": ids::encode(line)}));
    let lost = settled(&mut s, sheet);
    assert_ne!(serial(&s), read, "the line's removal reads the note again");
    assert_eq!(arrows(&lost), 0, "no leader to a deleted line");
    assert_eq!(bytes(&lost.scene), bytes(&built(&s, sheet).scene));

    run(&mut s, "edit.undo", json!({}));
    let back = settled(&mut s, sheet);
    assert_eq!(bytes(&back.scene), bytes(&pointed.scene), "the undo draws the leader again");
}
/// Dimensions and centre annotations share the provider's cache; neither edit can discard the
/// other, and the title block stays above both as in a sheet with dimensions alone.
#[test]
fn centre_annotations_coexist_with_dimensions_and_title_block() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let dimension = top_edge(&mut s, front);
    let added = run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
    let line = ids::decode(added["line"].as_str().unwrap()).unwrap();
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(&mut drawing.sheets[0]).title_block = Some(solidcraft_geom::title_block::default_block());
    s.doc_mut().put_drawing(Arc::new(drawing));
    let first = settled(&mut s, sheet);
    assert_eq!(bytes(&first.scene), bytes(&built(&s, sheet).scene));
    let kinds: Vec<_> = first.scene.groups.iter().map(|group| group.kind).collect();
    let position = |kind| kinds.iter().position(|found| *found == kind).unwrap();
    assert!(position(ObjectKind::View) < position(ObjectKind::Dimension));
    assert!(position(ObjectKind::Dimension) < position(ObjectKind::CentreLine));
    assert_eq!(kinds.last(), Some(&ObjectKind::TitleBlock));
    assert!(first.dimensions.iter().any(|state| state.dimension == dimension && state.drawn));
    assert!(first.objects.iter().any(|object| object.object == line && object.kind == ObjectKind::CentreLine));

    run(&mut s, "drawing.dimension.edit", json!({"dimension": ids::encode(dimension), "set": {"offset_mm": 20.0}}));
    let edited_dimension = settled(&mut s, sheet);
    assert_ne!(group_of(&first.scene, dimension), group_of(&edited_dimension.scene, dimension));
    assert_eq!(group_of(&first.scene, line), group_of(&edited_dimension.scene, line));
    assert_eq!(bytes(&edited_dimension.scene), bytes(&built(&s, sheet).scene));

    run(&mut s, "drawing.center_line.edit", json!({"line": ids::encode(line), "overshoot_mm": 4.0}));
    let edited_line = settled(&mut s, sheet);
    assert_ne!(group_of(&edited_dimension.scene, line), group_of(&edited_line.scene, line));
    assert_eq!(group_of(&edited_dimension.scene, dimension), group_of(&edited_line.scene, dimension));
    assert_eq!(edited_dimension.dimensions, edited_line.dimensions);
    assert_eq!(bytes(&edited_line.scene), bytes(&built(&s, sheet).scene));
}

/// Manual centre marks, manual centre lines and automatic centre marks take their stroke width and
/// dash proportions from their view's resolved `LineGroup` (`LineKind::Centre.width_mm`, ASME
/// Y14.2-2014 §3.1 Table 2 and ISO 128-20), matching thin dimension lines across drawing, sheet
/// and view overrides in both one-shot and cached scenes.
#[test]
fn centre_marks_and_lines_follow_view_line_group() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 52, "base": [40, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"], "name": "Hole"}),
    );
    let state = s.model.state();
    let mesh = state.body("Block").unwrap().mesh();
    let centre = solidcraft_kernel::api::record::Vec3::new(40.0, 0.0, 10.0);
    let edge = mesh.edges.iter().position(|line| !line.is_empty() && line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6)).unwrap();
    let (mut s, sheet, [front, top]) = front_and_top_of(s);
    let mark =
        run(&mut s, "drawing.center_mark.add", json!({"view": ids::encode(front), "edge": {"body": "Block", "index": edge}, "overshoot_mm": 2.0}));
    let mark_id = ids::decode(mark["mark"].as_str().unwrap()).unwrap();
    let line = run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
    let line_id = ids::decode(line["line"].as_str().unwrap()).unwrap();
    let top_line = run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(top), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
    let top_line_id = ids::decode(top_line["line"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    let check_group = |group: &Group, expected: LineGroup| {
        let want = LineKind::Centre.width_mm(expected);
        let want_pattern = [24.0 * want, 3.0 * want, 0.5 * want, 3.0 * want];
        assert!(!group.items.is_empty());
        for item in &group.items {
            let Item::Stroke { width_mm, pattern: Some(pattern), .. } = item else { panic!("expected dashed stroke: {item:?}") };
            assert_eq!(*width_mm, want, "{expected:?} {:?}", group.kind);
            assert_eq!(pattern.lengths_mm.len(), 4);
            for (got, want_len) in pattern.lengths_mm.iter().zip(want_pattern) {
                assert!((got - want_len).abs() < 1e-12, "{expected:?}: {got} vs {want_len}");
            }
        }
    };
    let check = |s: &mut Session, expected_front: LineGroup, expected_top: LineGroup| {
        let once = built(s, sheet).scene;
        let cached = settled(s, sheet).scene;
        assert_eq!(bytes(&once), bytes(&cached));
        for scene in [&once, &cached] {
            let manual_mark = scene.groups.iter().find(|g| g.kind == ObjectKind::CentreMark && g.object == mark_id).unwrap();
            let manual_line = scene.groups.iter().find(|g| g.kind == ObjectKind::CentreLine && g.object == line_id).unwrap();
            let projected_line = scene.groups.iter().find(|g| g.kind == ObjectKind::CentreLine && g.object == top_line_id).unwrap();
            let auto_marks = automatic_scene_groups(scene, front);
            assert_eq!(auto_marks.len(), 1);
            for group in [manual_mark, manual_line, &auto_marks[0]] {
                check_group(group, expected_front);
            }
            check_group(projected_line, expected_top);
        }
    };
    check(&mut s, LineGroup::Mm0_5, LineGroup::Mm0_5);
    run(&mut s, "drawing.set", json!({"line_group": "0.7"}));
    check(&mut s, LineGroup::Mm0_7, LineGroup::Mm0_7);
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "line_group": "1"}));
    check(&mut s, LineGroup::Mm1, LineGroup::Mm1);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"line_group": "0.35"}}));
    check(&mut s, LineGroup::Mm0_35, LineGroup::Mm0_35);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"line_group": "0.7"}}));
    check(&mut s, LineGroup::Mm0_35, LineGroup::Mm0_7);
}

/// View notes, centre annotations and sheet notes share the scene and export without losing one
/// another when a sheet note changes and the provider assembles the sheet again.
#[test]
fn centre_annotations_and_notes_share_the_scene_and_export() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let view_note = view_note(&mut s, front, None, [0.0, -30.0], sheet_of_count());
    let sheet_note = sheet_note(&mut s, sheet, [60.0, 40.0], json!("General note"));
    let added = run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
    let line = ids::decode(added["line"].as_str().unwrap()).unwrap();
    let shown = settled(&mut s, sheet);
    let once = built(&s, sheet);
    assert_eq!((bytes(&shown.scene), &shown.notes, &shown.annotation_failures), (bytes(&once.scene), &once.notes, &once.annotation_failures));
    let positions = |scene: &Scene| {
        let at = |id| scene.groups.iter().position(|group| group.object == id).unwrap();
        (at(view_note), at(line), at(sheet_note))
    };
    let (view_at, line_at, sheet_at) = positions(&shown.scene);
    assert!(view_at < line_at && line_at < sheet_at);
    assert_eq!(text_and_tips(group_of(&shown.scene, view_note)).0, vec!["Sheet 1 of 1".to_string()]);

    run(&mut s, "drawing.note.edit", json!({"note": ids::encode(sheet_note), "set": {"content": "Revised note"}}));
    let revised = settled(&mut s, sheet);
    assert_eq!(text_and_tips(group_of(&revised.scene, sheet_note)).0, vec!["Revised note".to_string()]);
    assert_eq!(group_of(&shown.scene, line), group_of(&revised.scene, line));
    assert_eq!(bytes(&revised.scene), bytes(&built(&s, sheet).scene));
    let reply = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let exported = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert_eq!(exported["notes"], reply["notes"]);
    assert_eq!(exported.get("annotation_failures"), reply.get("annotation_failures"));
}

#[test]
fn centre_annotations_and_dimension_inspect_keep_the_deferred_sheet_contract() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let dimension = top_edge(&mut s, front);
    view_note(&mut s, front, None, [0.0, -30.0], sheet_of_count());
    let added = run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
    let line = ids::decode(added["line"].as_str().unwrap()).unwrap();
    let accepted = settled(&mut s, sheet);
    let inspect = run(&mut s, "drawing.dimension.inspect", json!({"dimension": ids::encode(dimension)}));
    assert!(inspect.get("layout").is_some(), "{inspect}");
    let export = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
    let current = run(&mut s, "drawing.dimension.inspect", json!({"dimension": ids::encode(dimension)}));
    assert!(current.get("layout").is_some(), "{current}");
    assert_ne!(inspect["layout"], current["layout"]);
    let held = settled(&mut s, sheet);
    assert!(held.stale.contains(&front));
    assert_eq!(bytes(&accepted.scene), bytes(&held.scene));
    assert_eq!(group_of(&accepted.scene, line), group_of(&held.scene, line));
    assert_eq!(run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}))["svg"], export["svg"]);
    run(&mut s, "drawing.update", json!({}));
    let updated = settled(&mut s, sheet);
    assert!(updated.stale.is_empty());
    assert_ne!(group_of(&accepted.scene, line), group_of(&updated.scene, line));
    assert_eq!(bytes(&updated.scene), bytes(&built(&s, sheet).scene));
}

#[test]
fn centre_annotations_on_configuration_views_are_refused_or_omitted() {
    let (mut s, sheet, [front, top], row) = configured_front_and_top();
    let dimension = top_edge(&mut s, front);
    let params = |view| json!({"view": ids::encode(view), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0});
    let added = run(&mut s, "drawing.center_line.add", params(front));
    let line = ids::decode(added["line"].as_str().unwrap()).unwrap();
    let accepted = settled(&mut s, sheet);
    let edit = json!({"view": ids::encode(front), "set": {"configuration": "Long"}});
    let error = s.execute("drawing.view.edit", &edit).unwrap_err().to_string();
    assert!(error.contains("configuration of its own with centre annotations"), "{error}");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"configuration": "Long"}}));
    for (command, params) in [
        ("drawing.center_line.add", params(top)),
        ("drawing.center_mark.add", json!({"view": ids::encode(top), "edge": [0, 0, 0], "overshoot_mm": 2.0})),
    ] {
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains("configuration of its own"), "{error}");
    }
    // A file can bring this combination. Keep the accepted frame until its job finishes.
    let mut d = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(d.views.iter_mut().find(|view| view.id == front).unwrap()).settings.configuration =
        Some(solidcraft_doc::drawing_view::ViewConfiguration::Row(row));
    s.doc_mut().put_drawing(Arc::new(d));
    let pending = extract(&mut s, sheet).unwrap();
    assert_eq!(group_of(&pending.scene, line), group_of(&accepted.scene, line));
    let updated = settled(&mut s, sheet);
    assert!(!updated.scene.groups.iter().any(|group| group.object == line));
    assert!(updated.annotation_failures.iter().any(|failure| failure.object == line && failure.reason.contains("configuration of its own")));
    assert!(updated.dimensions.iter().any(|state| state.dimension == dimension && state.drawn));
    assert_eq!(bytes(&updated.scene), bytes(&built(&s, sheet).scene));
    let inspected = run(&mut s, "drawing.center_line.inspect", json!({"line": ids::encode(line)}));
    assert!(inspected["warnings"].as_array().unwrap().iter().any(|warning| warning.as_str().unwrap().contains("configuration of its own")));
}

#[test]
fn centre_annotations_wait_for_their_view_and_keep_its_old_frame_until_redrawn() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let added = run(
        &mut s,
        "drawing.center_line.add",
        json!({
            "view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0
        }),
    );
    let line = ids::decode(added["line"].as_str().unwrap()).unwrap();
    let first = extract(&mut s, sheet).unwrap();
    assert!(!first.scene.groups.iter().any(|g| g.object == line), "an undrawn view has no annotation frame");
    let old = settled(&mut s, sheet);
    assert!((reach(group_of(&old.scene, line)).2 - 54.0).abs() < 1e-6);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
    let pending = extract(&mut s, sheet).unwrap();
    assert!(pending.stale.contains(&front));
    assert_eq!(group_of(&pending.scene, front), group_of(&old.scene, front));
    assert_eq!(group_of(&pending.scene, line), group_of(&old.scene, line), "old view and annotation remain one snapshot");
    let current = settled(&mut s, sheet);
    assert!((reach(group_of(&current.scene, line)).2 - 104.0).abs() < 1e-6);
    assert_eq!(bytes(&current.scene), bytes(&built(&s, sheet).scene));
}

#[test]
fn a_centre_annotation_is_omitted_when_its_view_exceeds_the_scene_budget() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let added = run(
        &mut s,
        "drawing.center_line.add",
        json!({
            "view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0
        }),
    );
    let line = ids::decode(added["line"].as_str().unwrap()).unwrap();
    settled(&mut s, sheet);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
    assert!(s.drawing_scenes.views[&front].marks.iter().any(|mark| mark.object == line && mark.group.is_some()));
    overfill(&mut s, front);
    let scene = extract(&mut s, sheet).unwrap();
    let status = &scene.views.iter().find(|v| v.view == front).unwrap().status;
    let Status::Failed(why) = status else { panic!("expected the oversized view to be omitted") };
    assert!(!scene.scene.groups.iter().any(|g| g.object == line));
    assert!(!scene.objects.iter().any(|object| object.object == line));
    assert!(scene.annotation_failures.iter().any(|failure| failure.object == line && failure.view == front && &failure.reason == why));
    assert!(s.drawing_scenes.views[&front].marks.iter().any(|mark| mark.object == line && mark.group.is_some()));
    scene.scene.validate().unwrap();
}

#[test]
fn deferred_reopen_keeps_centre_annotations_with_their_view_until_update() {
    let (mut s, sheet, front, _, drawing) = holed();
    let state = s.model.state();
    let mesh = state.body("Block").unwrap().mesh();
    let centre = cad_values::Vec3::new(50.0, 0.0, 10.0);
    let edge = mesh.edges.iter().position(|line| !line.is_empty() && line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6)).unwrap();
    let mark =
        run(&mut s, "drawing.center_mark.add", json!({"view": ids::encode(front), "edge": {"body": "Block", "index": edge}, "overshoot_mm": 2.0}));
    let mark = ids::decode(mark["mark"].as_str().unwrap()).unwrap();
    let line = run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
    let line = ids::decode(line["line"].as_str().unwrap()).unwrap();
    let dimension = front_edge(&mut s, front);
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    extract(&mut s, sheet).unwrap();
    run(&mut s, "drawing.update", json!({}));
    let before = settled(&mut s, sheet);
    let previous: Vec<_> = [front, dimension, mark, line].into_iter().map(|id| bytes_of(group_of(&before.scene, id))).collect();
    run(&mut s, "drawing.close", json!({}));
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    // A background file export reads the scratch copy before the window takes its kept lines back.
    let request = json!({"sheet": ids::encode(sheet), "format": "svg"});
    let scratch = s.scratch_as_shown().execute("drawing.export", &request).unwrap();
    let svg = scratch["svg"].as_str().unwrap();
    for (id, kind) in [(mark, "centre_mark"), (line, "centre_line")] {
        assert!(svg.contains(&format!("<g data-object=\"{id}\" data-kind=\"{kind}\">")));
    }
    let session = run(&mut s, "drawing.export", request);
    assert_eq!((&scratch["svg"], &scratch["out_of_date"]), (&session["svg"], &session["out_of_date"]));
    let held = settled(&mut s, sheet);
    assert!(held.stale.contains(&front));
    let held_groups: Vec<_> = [front, dimension, mark, line].into_iter().map(|id| bytes_of(group_of(&held.scene, id))).collect();
    assert_eq!(held_groups, previous, "the old view, dimension and both annotations are retained together");
    assert!(begin(&mut s).is_none(), "a deferred view cannot start an update");
    run(&mut s, "drawing.update", json!({}));
    let updated = settled(&mut s, sheet);
    assert!(!updated.stale.contains(&front));
    assert_eq!(bytes(&updated.scene), bytes(&built(&s, sheet).scene));
}

#[test]
fn centre_annotations_follow_accepted_jobs_and_ignore_cancelled_or_reordered_results() {
    for latest_first in [false, true] {
        let (mut s, sheet, front, _, _) = holed();
        let state = s.model.state();
        let mesh = state.body("Block").unwrap().mesh();
        let centre = cad_values::Vec3::new(50.0, 0.0, 10.0);
        let edge = mesh.edges.iter().position(|line| !line.is_empty() && line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6)).unwrap();
        let mark = run(
            &mut s,
            "drawing.center_mark.add",
            json!({"view": ids::encode(front), "edge": {"body": "Block", "index": edge}, "overshoot_mm": 2.0}),
        );
        let mark = ids::decode(mark["mark"].as_str().unwrap()).unwrap();
        let line = run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
        let line = ids::decode(line["line"].as_str().unwrap()).unwrap();
        let before = settled(&mut s, sheet);
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
        let held = extract(&mut s, sheet).unwrap();
        for id in [front, mark, line] {
            assert_eq!(group_of(&held.scene, id), group_of(&before.scene, id));
        }
        let draw_front = |s: &mut Session| {
            let (d, views, state) = drawable(s).unwrap();
            let (_, view, _) = views.into_iter().find(|(id, ..)| *id == front).unwrap();
            Job(Work::View(Box::new(job_for(s, &d, front, view, state, Vec::new())))).run()
        };
        let earlier = draw_front(&mut s);
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:4"}}));
        extract(&mut s, sheet).unwrap();
        let latest = draw_front(&mut s);
        let built_now = built(&s, sheet);
        let assert_shown = |s: &mut Session, expected: &Scene| {
            let now = extract(s, sheet).unwrap();
            for id in [front, mark, line] {
                assert_eq!(group_of(&now.scene, id), group_of(expected, id));
            }
        };
        if latest_first {
            assert!(finish(&mut s, latest));
            assert_shown(&mut s, &built_now.scene);
            assert!(!finish(&mut s, earlier));
        } else {
            assert!(!finish(&mut s, earlier));
            assert_shown(&mut s, &before.scene);
            assert!(finish(&mut s, latest));
        }
        assert_shown(&mut s, &built_now.scene);
        let end = settled(&mut s, sheet);
        assert_eq!(bytes(&end.scene), bytes(&built(&s, sheet).scene));
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
        extract(&mut s, sheet).unwrap();
        let cancelled = begin(&mut s).unwrap().run();
        cancel(&mut s);
        assert!(!finish(&mut s, cancelled));
        let after = extract(&mut s, sheet).unwrap();
        for id in [front, mark, line] {
            assert_eq!(group_of(&after.scene, id), group_of(&end.scene, id));
        }
        assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:2"}}));
        extract(&mut s, sheet).unwrap();
        let stale = begin(&mut s).unwrap().run();
        run(&mut s, "drawing.center_line.edit", json!({"line": ids::encode(line), "overshoot_mm": 3.0}));
        assert!(!finish(&mut s, stale), "an annotation edit invalidates the in-flight job");
        let end = settled(&mut s, sheet);
        assert_eq!(bytes(&end.scene), bytes(&built(&s, sheet).scene));
    }
}

/// A valid association can project outside the paper limits after its occurrence is hidden.
/// An annotation failure must not leave the view job waiting forever.
#[test]
fn an_off_paper_centre_line_does_not_prevent_view_publication() {
    let mut s = Session::default();
    let first = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube", "operation": "new"}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [300000, 0, 0]}))["occurrence"].as_u64().unwrap();
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    let dimension = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": ids::encode(front), "kind": {"linear": {
            "a": {"point": [0, 0, 0], "path": [first]}, "b": {"point": [10, 0, 0], "path": [first]}
        }}}),
    );
    let dimension = ids::decode(dimension["dimension"].as_str().unwrap()).unwrap();
    let valid = run(
        &mut s,
        "drawing.center_line.add",
        json!({"view": ids::encode(front), "a": {"point": [0, 0, 0], "path": [first]}, "b": {"point": [10, 0, 0], "path": [first]}, "overshoot_mm": 2.0}),
    );
    let valid = ids::decode(valid["line"].as_str().unwrap()).unwrap();
    let invalid = run(
        &mut s,
        "drawing.center_line.add",
        json!({"view": ids::encode(front), "a": {"point": [300000, 0, 0], "path": [second]}, "b": {"point": [300010, 0, 0], "path": [second]}, "overshoot_mm": 2.0}),
    );
    let invalid = ids::decode(invalid["line"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"hide": [[second]]}}));
    extract(&mut s, sheet).unwrap();
    loop {
        let job = begin(&mut s).expect("the annotated view needs drawing");
        let Work::View(view_job) = &job.0 else { panic!("expected a view job") };
        let is_front = view_job.ticket.view == front;
        let accepted = finish(&mut s, job.run());
        if is_front {
            assert!(accepted, "a bad annotation must not prevent its view from being published");
            let published = extract(&mut s, sheet).unwrap();
            assert!(published.scene.groups.iter().any(|group| group.object == front));
            assert!(published.dimensions.iter().any(|state| state.dimension == dimension && state.drawn));
            assert!(published.scene.groups.iter().any(|group| group.object == valid));
            assert!(published.annotation_failures.iter().any(|failure| failure.object == invalid));
            break;
        }
        assert!(accepted, "the other view should be published");
    }
    let shown = settled(&mut s, sheet);
    let one_shot = built(&s, sheet);
    assert!(shown.stale.is_empty());
    assert_eq!(bytes(&shown.scene), bytes(&one_shot.scene));
    assert!(shown.scene.groups.iter().any(|group| group.object == front));
    assert!(shown.scene.groups.iter().any(|group| group.object == valid));
    assert!(!shown.scene.groups.iter().any(|group| group.object == invalid));
    assert_eq!(shown.annotation_failures, one_shot.annotation_failures);
    assert_eq!(shown.annotation_failures.len(), 1);
    let failure = &shown.annotation_failures[0];
    assert_eq!((failure.object, failure.view, failure.kind), (invalid, front, ObjectKind::CentreLine));
    assert!(failure.reason.contains("coordinate limit"), "{:?}", failure);
    let checked_failure = |s: &mut Session| {
        let check = run(s, "drawing.check", json!({"sheet": ids::encode(sheet)}));
        check["findings"].as_array().unwrap().iter().any(|finding| {
            finding["kind"] == "failed"
                && finding["object"]["kind"] == "centre_line"
                && finding["object"]["id"] == json!(ids::encode(invalid))
                && finding["why"].as_str().is_some_and(|why| why.contains("coordinate limit"))
        })
    };
    assert!(checked_failure(&mut s), "the check reports the accepted annotation failure");
    let params = json!({"sheet": ids::encode(sheet)});
    let scene = run(&mut s, "drawing.scene", params.clone());
    let export = run(&mut s, "drawing.export", params);
    assert_eq!(scene["annotation_failures"], export["annotation_failures"]);
    let export_schema = output_schema_for::<crate::schema::drawing_export::ExportResult>();
    assert!(conforms(export_schema.as_value(), export_schema.as_value(), &export), "{export}");
    assert_eq!(scene["annotation_failures"][0]["object"], ids::encode(invalid));
    assert!(scene["annotation_failures"][0]["reason"].as_str().unwrap().contains("coordinate limit"));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &scene), "{scene}");

    // An unaccepted job cannot replace either the view or its annotation failures.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:1"}}));
    let pending = extract(&mut s, sheet).unwrap();
    assert!(pending.stale.contains(&front));
    assert_eq!(pending.annotation_failures, shown.annotation_failures);
    let cancelled = begin(&mut s).unwrap().run();
    cancel(&mut s);
    assert!(!finish(&mut s, cancelled));
    assert_eq!(extract(&mut s, sheet).unwrap().annotation_failures, shown.annotation_failures);
    let updated = settled(&mut s, sheet);
    assert_eq!(updated.annotation_failures, built(&s, sheet).annotation_failures);

    // Closing a deferred drawing retains failures along with the last shown view.
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    extract(&mut s, sheet).unwrap();
    run(&mut s, "drawing.update", json!({}));
    let before_close = settled(&mut s, sheet);
    let drawing = s.open_drawing.unwrap();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let reopened = extract(&mut s, sheet).unwrap();
    assert_eq!(reopened.annotation_failures, before_close.annotation_failures);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:4"}}));
    let held = extract(&mut s, sheet).unwrap();
    assert_eq!(held.annotation_failures, before_close.annotation_failures);
    assert!(checked_failure(&mut s), "a deferred check retains the accepted failure");
    run(&mut s, "drawing.update", json!({}));
    let recovered = settled(&mut s, sheet);
    assert!(recovered.annotation_failures.is_empty());
    assert!(recovered.scene.groups.iter().any(|group| group.object == invalid));
    assert!(!checked_failure(&mut s), "the check clears the failure after the update");
}

/// A crowded sheet drops only the annotation that does not fit, and keeps a later smaller one.
#[test]
fn centre_annotations_respect_the_cumulative_paper_budget() {
    let (s, sheet, [front, _]) = front_and_top();
    let d = s.drawing("test").unwrap().clone();
    let record = sheet_of(&d, sheet).unwrap();
    let mut assembly = assemble_for_test(record, Projection::Third, &labels(record), &[], &[], std::iter::empty::<(u64, Vec2, Drawn)>()).unwrap();
    let stroke = Item::Stroke { path: vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::X }], closed: false, width_mm: 0.18, pattern: None };
    // Group records are one plus two per stroke. Leave three or four records for the line.
    let count = (MAX_RECORDS - assembly.records - 4) / 2;
    let filler = Group { object: front, kind: ObjectKind::View, items: vec![stroke.clone(); count] };
    assembly.add(&filler, &[], Vec2::ZERO, DrawnFor::View).unwrap_or_else(|_| panic!("filler fits"));
    let mark = |object, kind, count| Mark {
        object,
        view: front,
        kind,
        group: Some(Group { object, kind, items: vec![stroke.clone(); count] }),
        why: None,
        fonts: Vec::new(),
        pending: false,
        rim: None,
    };
    assembly.add_centre_annotations([mark(1, ObjectKind::CentreMark, 2), mark(2, ObjectKind::CentreLine, 1)]);
    assert_eq!(assembly.annotation_failures.len(), 1);
    let failure = &assembly.annotation_failures[0];
    assert_eq!((failure.object, failure.view, failure.kind), (1, front, ObjectKind::CentreMark));
    assert!(failure.reason.contains("record budget"));
    let (scene, _, objects, _, _, _) = assembly.finish().unwrap();
    assert!(!scene.groups.iter().any(|g| g.object == 1));
    assert!(scene.groups.iter().any(|g| g.object == 2));
    assert!(objects.iter().any(|o| o.object == 2));
}

#[test]
fn automatic_marks_share_manual_strokes_and_refresh_the_cached_scene() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"}));
    for x in [20, 40, 60, 80] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius":6,"height":52,"base":[x,-1,10],"axis":"Y","operation":"cut","targets":["Block"],"name":format!("Hole{x}")}),
        );
    }
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    let set = "drawing.auto_center_mark.set";
    run(&mut s, set, json!({"view":view,"enabled":true}));
    let automatic =
        |scene: &Scene| scene.groups.iter().filter(|g| g.kind == ObjectKind::CentreMark && g.object == front).cloned().collect::<Vec<_>>();
    let once = built(&s, sheet).scene;
    let initial = automatic(&once);
    assert_eq!(initial.len(), 4);
    let shown = settled(&mut s, sheet);
    assert_eq!(automatic(&shown.scene), initial);
    let middles: Vec<Vec2> = initial.iter().map(reach).map(|(lo, hi, _)| (lo + hi) * 0.5).collect();
    assert_eq!(shown.mark_middles.len(), 4);
    assert!(middles.iter().all(|middle| shown.mark_middles.iter().any(|one| one.dist(*middle) < 1e-9)), "{:?}", shown.mark_middles);
    assert_eq!(built(&s, sheet).mark_middles, shown.mark_middles);
    let (lo, hi, _) = reach(&initial[0]);
    let point = (lo + hi) * 0.5;
    let hit = run(&mut s, "drawing.scene.hit", json!({"sheet":ids::encode(sheet),"point_mm":[point.x,point.y],"band_mm":0.0}));
    assert_eq!(hit["hit"]["kind"], "view", "automatic marks must not create selectable objects");
    assert_eq!(hit["hit"]["object"], view);
    for group in &initial {
        assert_eq!(group.items.len(), 2);
        for item in &group.items {
            let Item::Stroke { path, pattern, .. } = item else { panic!("expected stroke") };
            assert!((path[0].length() - 10.0).abs() < 1e-6);
            assert!(pattern.is_some());
        }
    }
    assert_eq!(run(&mut s, set, json!({"view":view,"enabled":true}))["changed"], false);
    assert_eq!(automatic(&extract(&mut s, sheet).unwrap().scene).len(), 4);
    let manual = run(&mut s, "drawing.center_mark.add", json!({"view":view,"edge":[26,0,10],"overshoot_mm":2.0}));
    let manual_id = ids::decode(manual["mark"].as_str().unwrap()).unwrap();
    let both = built(&s, sheet).scene;
    assert_eq!(bytes(&both), bytes(&settled(&mut s, sheet).scene));
    let manually_drawn = both.groups.iter().find(|g| g.object == manual_id && g.kind == ObjectKind::CentreMark).unwrap();
    assert!(automatic(&both).iter().any(|g| g.items == manually_drawn.items));
    let reply = run(&mut s, CMD, json!({"sheet":ids::encode(sheet)}));
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let selectable_marks: Vec<_> = reply["objects"].as_array().unwrap().iter().filter(|object| object["kind"] == "centre_mark").collect();
    assert_eq!(selectable_marks.len(), 1);
    assert_eq!(selectable_marks[0]["object"], ids::encode(manual_id));
    run(&mut s, "drawing.auto_center_mark.exclude", json!({"view":view,"edge":[26,0,10]}));
    let excluded = extract(&mut s, sheet).unwrap().scene;
    assert_eq!(automatic(&excluded).len(), 3);
    assert_eq!(automatic(&built(&s, sheet).scene), automatic(&excluded));
    assert!(excluded.groups.iter().any(|g| g.object == manual_id && g.kind == ObjectKind::CentreMark));
    // Exercise the saved rule through the actual design-file lifecycle, not just record JSON.
    let folder = crate::tests::Folder::new("auto-centre-marks");
    let path = folder.path("marks.solidcraft");
    let drawing_id = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "file.save", json!({"path":path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path":path}));
    run(&mut reopened, "drawing.open", json!({"drawing":drawing_id}));
    assert_eq!(automatic(&settled(&mut reopened, sheet).scene), automatic(&excluded));
    assert_eq!(run(&mut reopened, "drawing.auto_center_mark.inspect", json!({"view":view}))["exclusions"][0]["status"], "ok");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(automatic(&extract(&mut s, sheet).unwrap().scene).len(), 4);
    run(&mut s, "drawing.view.edit", json!({"view":view,"set":{"place":{"at":[200.0,150.0]},"scale":"1:1"}}));
    let scaled = settled(&mut s, sheet).scene;
    assert_eq!(automatic(&built(&s, sheet).scene), automatic(&scaled));
    for group in automatic(&scaled) {
        for item in &group.items {
            let Item::Stroke { path, .. } = item else { panic!("expected stroke") };
            assert!((path[0].length() - 16.0).abs() < 1e-6);
        }
    }
    run(&mut s, "edit.undo", json!({}));
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius":3,"height":52,"base":[5,-1,10],"axis":"Y","operation":"cut","targets":["Block"],"name":"Hole5"}));
    run(&mut s, "drawing.open", json!({"drawing":drawing}));
    assert_eq!(automatic(&settled(&mut s, sheet).scene).len(), 5);
    assert_eq!(automatic(&built(&s, sheet).scene), automatic(&settled(&mut s, sheet).scene));
    let exported = run(&mut s, "drawing.export", json!({"sheet":ids::encode(sheet)}));
    assert!(exported["svg"].as_str().unwrap().contains("stroke-dasharray="));
}

#[test]
fn automatic_marks_distinguish_placed_occurrences_and_exclusions() {
    let mut s = Session::default();
    let first = run(&mut s, "component.create", json!({"name":"Part"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block","operation":"new"}));
    run(&mut s, "solid.cylinder", json!({"radius":6,"height":52,"base":[40,-1,10],"axis":"Y","operation":"cut","targets":["Block"],"name":"Hole"}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first,"translate":[120,0,0]}))["occurrence"].as_u64().unwrap();
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view":view,"enabled":true}));
    let automatic =
        |scene: &Scene| scene.groups.iter().filter(|g| g.kind == ObjectKind::CentreMark && g.object == front).cloned().collect::<Vec<_>>();
    let all = automatic(&settled(&mut s, sheet).scene);
    assert_eq!(all.len(), 2);
    let first_center = (reach(&all[0]).0 + reach(&all[0]).1) * 0.5;
    let second_center = (reach(&all[1]).0 + reach(&all[1]).1) * 0.5;
    assert!((first_center.dist(second_center) - 60.0).abs() < 1e-6);
    let manual =
        run(&mut s, "drawing.center_mark.add", json!({"view": view, "edge": {"point": [166, 0, 10], "path": [second]}, "overshoot_mm": 2.0}))["mark"]
            .clone();
    let line = run(
        &mut s,
        "drawing.center_line.add",
        json!({"view": view, "a": {"point": [0, 0, 0], "path": [first]}, "b": {"point": [120, 0, 0], "path": [second]}, "overshoot_mm": 2.0}),
    )["line"]
        .clone();
    let manual_id = ids::decode(manual.as_str().unwrap()).unwrap();
    let line_id = ids::decode(line.as_str().unwrap()).unwrap();
    settled(&mut s, sheet);
    // Filtering uses the resolved saved view, not the visible-line result. The old marks
    // remain with the old view until its filtered frame is accepted.
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"hide": [[second]]}}));
    assert_eq!(automatic(&extract(&mut s, sheet).unwrap().scene).len(), 2);
    let hidden = settled(&mut s, sheet).scene;
    assert_eq!(automatic(&hidden).len(), 1);
    assert!(hidden.groups.iter().any(|group| group.object == manual_id && group.kind == ObjectKind::CentreMark));
    assert!(hidden.groups.iter().any(|group| group.object == line_id && group.kind == ObjectKind::CentreLine));
    let warning = json!([format!("view {view} doesn't draw this part now: its hide leaves out occurrence path [{second}]")]);
    for (command, params) in [("drawing.center_mark.inspect", json!({"mark": manual})), ("drawing.center_line.inspect", json!({"line": line}))] {
        let inspected = run(&mut s, command, params);
        assert_eq!(inspected["status"], "ok");
        assert_eq!(inspected["warnings"], warning);
    }
    let projected =
        s.drawing("test").unwrap().views.iter().find(|v| matches!(v.kind, ViewKind::Projected { parent, .. } if parent == front)).unwrap().id;
    let resolved = s.drawing("test").unwrap().resolve_view(projected).unwrap();
    let shown = crate::drawing_view::shown(&s).unwrap();
    assert_eq!(
        shown.of_view(&crate::drawing_view::DrawnView::own(resolved)).bodies.iter().map(|body| body.path.clone()).collect::<Vec<_>>(),
        vec![vec![first]]
    );
    assert!(s.execute("drawing.auto_center_mark.exclude", &json!({"view": view, "edge": {"point": [166,0,10], "path": [second]}})).is_err());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(automatic(&settled(&mut s, sheet).scene).len(), 2);
    assert!(run(&mut s, "drawing.center_mark.inspect", json!({"mark": manual}))["warnings"].is_null());
    assert!(run(&mut s, "drawing.center_line.inspect", json!({"line": line}))["warnings"].is_null());
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"source": {"occurrences": [[first]]}}}));
    assert_eq!(automatic(&extract(&mut s, sheet).unwrap().scene).len(), 2);
    assert_eq!(automatic(&settled(&mut s, sheet).scene).len(), 1);
    let warning = json!([format!("view {view} doesn't draw this part now: its source draws only the occurrences it chose")]);
    assert_eq!(run(&mut s, "drawing.center_mark.inspect", json!({"mark": manual}))["warnings"], warning);
    assert_eq!(run(&mut s, "drawing.center_line.inspect", json!({"line": line}))["warnings"], warning);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(automatic(&settled(&mut s, sheet).scene).len(), 2);
    let exclusion = run(&mut s, "drawing.auto_center_mark.exclude", json!({"view":view,"edge":{"point":[46,0,10],"path":[first]}}));
    assert_eq!(exclusion["exclusions"][0]["reference"]["path"], json!([first]));
    assert_eq!(automatic(&settled(&mut s, sheet).scene).len(), 1);
    assert_eq!(automatic(&built(&s, sheet).scene), automatic(&settled(&mut s, sheet).scene));
    run(&mut s, "drawing.auto_center_mark.exclude", json!({"view":view,"edge":{"point":[166,0,10],"path":[second]}}));
    assert!(automatic(&settled(&mut s, sheet).scene).is_empty());
}

#[test]
fn automatic_mark_considers_a_hole_occluded_by_another_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"}));
    run(&mut s, "solid.cylinder", json!({"radius":6,"height":52,"base":[40,-1,10],"axis":"Y","operation":"cut","targets":["Block"],"name":"Hole"}));
    run(&mut s, "solid.box", json!({"corner":[0,-10,0],"length":100,"width":5,"height":20,"body_name":"Cover","operation":"new"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view":ids::encode(front),"enabled":true}));
    let scene = settled(&mut s, sheet).scene;
    let marks: Vec<_> = scene.groups.iter().filter(|g| g.kind == ObjectKind::CentreMark && g.object == front).collect();
    assert_eq!(marks.len(), 1);
    let (lo, hi, _) = reach(marks[0]);
    let centre = (lo + hi) * 0.5;
    let view = scene.groups.iter().find(|g| g.kind == ObjectKind::View && g.object == front).unwrap();
    let visible_rim = view
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Stroke { path, .. } => Some(path),
            _ => None,
        })
        .flatten()
        .flat_map(|segment| [segment.start(), segment.end()])
        .any(|point| (point.dist(centre) - 3.0).abs() < 1e-4);
    assert!(!visible_rim, "the cover should occlude the hole's visible lines");
    assert_eq!(automatic_scene_groups(&built(&s, sheet).scene, front), automatic_scene_groups(&scene, front));
}

fn automatic_scene_groups(scene: &Scene, view: u64) -> Vec<Group> {
    scene.groups.iter().filter(|group| group.kind == ObjectKind::CentreMark && group.object == view).cloned().collect()
}

/// The automatic centre lines a view's rule draws: its automatic groups of one straight stroke.
fn automatic_lines(scene: &Scene, view: u64) -> Vec<[Vec2; 2]> {
    automatic_scene_groups(scene, view)
        .iter()
        .filter_map(|group| match group.items.as_slice() {
            [Item::Stroke { path, pattern: Some(_), .. }] => match path.as_slice() {
                [Seg2::Line { a, b }] => Some([*a, *b]),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Where view `view` draws model point `p` on the settled sheet.
fn paper_of(s: &Session, sheet: u64, view: u64, p: Vec3) -> Vec2 {
    let d = s.drawing("test").unwrap().clone();
    let centre = views_on(s, &d, sheet).unwrap().into_iter().find(|(id, ..)| *id == view).unwrap().2;
    s.drawing_scenes.views[&view].drawn.frame.unwrap().to_paper(p) + centre
}

/// The one automatic centre line of `view` runs from model point `a` to `b` as the view draws them,
/// 2 mm further at each end.
fn assert_one_axis_line(s: &mut Session, sheet: u64, view: u64, a: Vec3, b: Vec3) {
    let scene = settled(s, sheet).scene;
    let lines = automatic_lines(&scene, view);
    assert_eq!(lines.len(), 1, "one centre line: {lines:?}");
    let (pa, pb) = (paper_of(s, sheet, view, a), paper_of(s, sheet, view, b));
    let way = (pb - pa) * (1.0 / (pb - pa).len());
    let want = [pa - way * 2.0, pb + way * 2.0];
    let [p, q] = lines[0];
    let near = |x: Vec2, y: Vec2| x.dist(y) < 1e-9;
    assert!((near(p, want[0]) && near(q, want[1])) || (near(p, want[1]) && near(q, want[0])), "{:?} vs {want:?}", lines[0]);
    assert_eq!(bytes(&scene), bytes(&built(s, sheet).scene), "the accepted scene is the one-shot one");
}

/// A shaft along X: radius 10, from x 0 to 80, its body `Shaft`.
fn shaft() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 80, "base": [0, 0, 0], "axis": "X", "body_name": "Shaft", "operation": "new"}));
    s
}

/// A shaft seen from the side draws one centre line along its axis, overshooting each end; the
/// front and the top both see it side-on, and neither draws a centre mark.
#[test]
fn a_shafts_side_view_draws_one_centre_line_along_its_axis() {
    let (mut s, sheet, [front, top]) = front_and_top_of(shaft());
    for view in [front, top] {
        run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(view), "enabled": true}));
    }
    for view in [front, top] {
        assert_one_axis_line(&mut s, sheet, view, Vec3::new(0.0, 0.0, 0.0), Vec3::new(80.0, 0.0, 0.0));
        assert_eq!(automatic_scene_groups(&settled(&mut s, sheet).scene, view).len(), 1, "a line and no mark");
    }
}

/// A stepped shaft's two diameters on one axis share one centre line over their whole length.
#[test]
fn a_stepped_shaft_shares_one_centre_line() {
    let mut s = shaft();
    let step = json!({"radius": 6, "height": 30, "base": [80, 0, 0], "axis": "X", "operation": "join", "targets": ["Shaft"]});
    run(&mut s, "solid.cylinder", step);
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    assert_one_axis_line(&mut s, sheet, front, Vec3::new(0.0, 0.0, 0.0), Vec3::new(110.0, 0.0, 0.0));
}

/// A hole seen end-on keeps its centre mark and draws no line; the top sees it from the side and
/// draws its centre line through the block, and so does a section view cut along its axis.
#[test]
fn a_hole_seen_side_on_draws_its_centre_line_and_end_on_its_mark() {
    let (mut s, sheet, front, _, _) = holed();
    let top = s.drawing("test").unwrap().views.iter().find(|v| v.id != front).unwrap().id;
    let section = add_full_section(&mut s, front, 50.0);
    for view in [front, top, section] {
        run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(view), "enabled": true}));
    }
    let scene = settled(&mut s, sheet).scene;
    assert_eq!((automatic_scene_groups(&scene, front).len(), automatic_lines(&scene, front).len()), (1, 0), "end-on: a mark, no line");
    for view in [top, section] {
        assert_one_axis_line(&mut s, sheet, view, Vec3::new(50.0, 0.0, 10.0), Vec3::new(50.0, 50.0, 10.0));
    }
}

/// Excluding a rim of one shaft drops that shaft's centre line only; including it brings it back.
#[test]
fn excluding_a_shafts_rim_drops_its_centre_line_only() {
    let mut s = shaft();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 60, "base": [0, 0, 40], "axis": "X", "body_name": "Pin", "operation": "new"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    assert_eq!(automatic_lines(&settled(&mut s, sheet).scene, front).len(), 2);
    let excluded = run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": view, "edge": [0.0, 7.0710678118654755, 7.0710678118654755]}));
    assert_eq!(excluded["exclusions"][0]["status"], "ok", "{excluded}");
    assert_one_axis_line(&mut s, sheet, front, Vec3::new(0.0, 0.0, 40.0), Vec3::new(60.0, 0.0, 40.0));
    let reference = excluded["exclusions"][0]["reference"].clone();
    run(&mut s, "drawing.auto_center_mark.include", json!({"view": view, "reference": reference}));
    assert_eq!(automatic_lines(&settled(&mut s, sheet).scene, front).len(), 2);
}

/// The sheet names each automatic centre line by its rim (#34859): a pick on its stroke finds it,
/// hiding it by that name drops it alone in one undo step, and `include` with `all` brings every
/// hidden one back in one more.
#[test]
fn an_automatic_line_picked_on_the_sheet_hides_alone_and_all_come_back() {
    let mut s = shaft();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 60, "base": [0, 0, 40], "axis": "X", "body_name": "Pin", "operation": "new"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    let lines = |s: &mut Session| settled(s, sheet).auto_marks.iter().filter(|mark| mark.view == front && mark.line).cloned().collect::<Vec<_>>();
    let shown = lines(&mut s);
    assert_eq!(shown.len(), 2, "{shown:?}");
    // A point on the first line's stroke, half way along it, picks that line and no other.
    let picked = &shown[0];
    let Some(Item::Stroke { path, .. }) = picked.items.first() else { panic!("a centre line is a stroke: {picked:?}") };
    let seg = path.first().unwrap();
    let on = seg.mid();
    assert_eq!(auto_mark_hit(&shown, on, 0.5), Some(0));
    assert_eq!(auto_mark_hit(&shown, on + Vec2::new(0.0, 30.0), 0.5), None, "away from both lines");
    let reference = serde_json::to_value(&picked.reference).unwrap();
    let steps = s.undo.len();
    let hidden = run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": view, "reference": reference}));
    assert_eq!(hidden["exclusions"][0]["status"], "ok", "{hidden}");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let left = lines(&mut s);
    assert_eq!(left.len(), 1);
    assert_ne!(left[0].reference, picked.reference, "the other line stays");
    let other = serde_json::to_value(&left[0].reference).unwrap();
    run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": view, "reference": other}));
    assert!(lines(&mut s).is_empty());
    // A rim named twice, or neither way, is refused; so is an include that names none.
    let both = json!({"view": view, "reference": reference, "edge": [0.0, 7.0710678118654755, 7.0710678118654755]});
    assert!(s.execute("drawing.auto_center_mark.exclude", &both).is_err());
    assert!(s.execute("drawing.auto_center_mark.exclude", &json!({"view": view})).is_err());
    assert!(s.execute("drawing.auto_center_mark.include", &json!({"view": view})).is_err());
    let steps = s.undo.len();
    let shown_again = run(&mut s, "drawing.auto_center_mark.include", json!({"view": view, "all": true}));
    assert_eq!(shown_again["exclusions"], json!([]), "{shown_again}");
    assert_eq!(s.undo.len(), steps + 1, "every hidden line back in one undo step");
    assert_eq!(lines(&mut s).len(), 2);
    run(&mut s, "edit.undo", json!({}));
    assert!(lines(&mut s).is_empty(), "undo hides both again");
}

/// A turned view turns the centre line with its shaft: it stays on the axis as the view draws it.
#[test]
fn a_turned_view_keeps_its_centre_line_on_the_axis() {
    let (mut s, sheet, [front, _]) = front_and_top_of(shaft());
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    for degrees in [30.0, 90.0] {
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"rotation": degrees}}));
        assert_one_axis_line(&mut s, sheet, front, Vec3::new(0.0, 0.0, 0.0), Vec3::new(80.0, 0.0, 0.0));
    }
}

/// Shafts of hostile sizes draw their line or say why, and never panic.
#[test]
fn hostile_shaft_sizes_never_panic() {
    for (radius, height) in [(1e-4, 1e-4), (1e-3, 5e4), (4e4, 1e-3), (1e5, 1e5)] {
        let mut s = Session::default();
        let made = s.execute(
            "solid.cylinder",
            &json!({"radius": radius, "height": height, "base": [0, 0, 0], "axis": "X", "body_name": "Shaft", "operation": "new"}),
        );
        if made.is_err() {
            continue;
        }
        let (mut s, sheet, [front, top]) = front_and_top_of(s);
        for view in [front, top] {
            run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(view), "enabled": true}));
        }
        let scene = settled(&mut s, sheet).scene;
        assert_eq!(bytes(&scene), bytes(&built(&s, sheet).scene), "{radius} {height}");
    }
}

#[test]
fn automatic_marks_follow_only_the_accepted_view_job() {
    let (mut s, sheet, front, _, _) = holed();
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    let before = settled(&mut s, sheet);
    assert_eq!(automatic_scene_groups(&before.scene, front).len(), 1);
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"scale": "1:1"}}));
    assert_eq!(automatic_scene_groups(&extract(&mut s, sheet).unwrap().scene, front), automatic_scene_groups(&before.scene, front));
    let stale = begin(&mut s).unwrap().run();
    run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": view, "edge": [56, 0, 10]}));
    assert!(!finish(&mut s, stale), "a changed exclusion invalidates the running job");
    let earlier = begin(&mut s).unwrap().run();
    let latest = begin(&mut s).unwrap().run();
    assert!(!finish(&mut s, earlier));
    assert!(finish(&mut s, latest));
    let end = settled(&mut s, sheet);
    assert!(automatic_scene_groups(&end.scene, front).is_empty());
    assert_eq!(bytes(&end.scene), bytes(&built(&s, sheet).scene));
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"scale": "1:4"}}));
    extract(&mut s, sheet).unwrap();
    let cancelled = begin(&mut s).unwrap().run();
    cancel(&mut s);
    assert!(!finish(&mut s, cancelled));
    assert!(automatic_scene_groups(&extract(&mut s, sheet).unwrap().scene, front).is_empty());
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&built(&s, sheet).scene));
}

/// The background copy takes a reopened held drawing's automatic marks with its kept view lines.
#[test]
fn a_reopened_held_drawing_exports_its_automatic_marks_from_the_background_copy() {
    let (mut s, sheet, front, _, _) = holed();
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    extract(&mut s, sheet).unwrap();
    run(&mut s, "drawing.update", json!({}));
    let before = settled(&mut s, sheet);
    let marks = automatic_scene_groups(&before.scene, front);
    assert_eq!(marks.len(), 1);
    let block = s.doc.features[0].id;
    in_the_model(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
    let request = json!({"sheet": ids::encode(sheet), "format": "svg"});
    let scratch = s.scratch_as_shown().execute("drawing.export", &request).unwrap();
    let session = run(&mut s, "drawing.export", request);
    assert_eq!((&scratch["svg"], &scratch["out_of_date"]), (&session["svg"], &session["out_of_date"]));
    let held = settled(&mut s, sheet);
    assert!(held.stale.contains(&front));
    assert_eq!(automatic_scene_groups(&held.scene, front), marks);
    run(&mut s, "drawing.update", json!({}));
    let updated = settled(&mut s, sheet);
    assert!(!updated.stale.contains(&front));
    assert_eq!(bytes(&updated.scene), bytes(&built(&s, sheet).scene));
}

#[test]
fn manual_centre_annotations_use_the_shared_sheet_hit_test() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 52, "base": [50, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"], "name": "Hole"}),
    );
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    let mark = run(&mut s, "drawing.center_mark.add", json!({"view": view, "edge": [56, 0, 10], "overshoot_mm": 2.0}));
    let mark = ids::decode(mark["mark"].as_str().unwrap()).unwrap();
    let line = run(&mut s, "drawing.center_line.add", json!({"view": view, "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
    let line = ids::decode(line["line"].as_str().unwrap()).unwrap();
    let scene = settled(&mut s, sheet);
    let ask = |s: &mut Session, id| {
        let (lo, hi, _) = reach(group_of(&scene.scene, id));
        let point = (lo + hi) * 0.5;
        run(s, "drawing.scene.hit", json!({"sheet": ids::encode(sheet), "point_mm": [point.x, point.y], "band_mm": 0.0}))
    };
    assert_eq!(ask(&mut s, mark)["hit"]["object"], ids::encode(mark));
    assert_eq!(ask(&mut s, line)["hit"]["object"], ids::encode(line));

    // The check reports both kinds when their visible strokes extend beyond the paper.
    run(&mut s, "drawing.center_mark.edit", json!({"mark": ids::encode(mark), "overshoot_mm": 1000.0}));
    run(&mut s, "drawing.center_line.edit", json!({"line": ids::encode(line), "overshoot_mm": 1000.0}));
    let check = run(&mut s, "drawing.check", json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<crate::schema::drawing_check::CheckResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &check), "{check}");
    let findings = check["findings"].as_array().unwrap();
    for (id, kind) in [(mark, "centre_mark"), (line, "centre_line")] {
        assert!(
            findings.iter().any(|finding| {
                finding["kind"] == "outside_sheet" && finding["object"]["kind"] == kind && finding["object"]["id"] == json!(ids::encode(id))
            }),
            "{check}"
        );
    }

    // A saved mark whose occurrence can no longer be found keeps its own failed finding.
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    let at = drawing.centre_mark_index(mark).unwrap();
    Arc::make_mut(drawing.centre_marks.get_mut(at).unwrap()).edge.path = vec![999];
    s.doc_mut().put_drawing(Arc::new(drawing));
    let check = run(&mut s, "drawing.check", json!({"sheet": ids::encode(sheet)}));
    assert!(
        check["findings"].as_array().unwrap().iter().any(|finding| {
            finding["kind"] == "failed" && finding["object"]["kind"] == "centre_mark" && finding["object"]["id"] == json!(ids::encode(mark))
        }),
        "{check}"
    );
}

#[test]
fn automatic_marks_ignore_an_uncaptured_occurrence_move_like_their_view() {
    let mut s = Session::default();
    let occurrence = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block", "operation": "new"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 52, "base": [40, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"], "name": "Hole"}),
    );
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-20, 0, 0], "body_name": "Anchor", "operation": "new"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    let before = settled(&mut s, sheet);
    let initial = automatic_scene_groups(&before.scene, front);
    assert_eq!(initial.len(), 1);
    in_the_model(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [30, 0, 0], "capture": false}));
    assert!(!s.pending_moves.is_empty());
    let pending = settled(&mut s, sheet);
    assert_eq!(automatic_scene_groups(&pending.scene, front), initial);
    assert_eq!(bytes(&pending.scene), bytes(&built(&s, sheet).scene));
    in_the_model(&mut s, "component.capture_position", json!({}));
    let captured = settled(&mut s, sheet);
    assert_ne!(automatic_scene_groups(&captured.scene, front), initial);
    assert_eq!(bytes(&captured.scene), bytes(&built(&s, sheet).scene));
}

#[test]
fn closing_and_deleting_a_drawing_cleans_up_its_retained_centre_annotations() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let drawing = s.open_drawing.unwrap();
    let line = run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(front), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
    let line = ids::decode(line["line"].as_str().unwrap()).unwrap();
    assert!(settled(&mut s, sheet).scene.groups.iter().any(|group| group.object == line));
    run(&mut s, "drawing.close", json!({}));
    assert!(
        s.drawing_scenes.kept.of(drawing).is_some_and(|kept| kept.views.values().any(|view| view.marks.iter().any(|group| group.object == line)))
    );
    assert!(s.drawing_scenes.views.is_empty() && s.drawing_scenes.last.is_none() && s.drawing_scenes.shown.is_none());
    run(&mut s, "drawing.delete", json!({"drawing": ids::encode(drawing)}));
    assert!(s.drawing_scenes.kept.of(drawing).is_none());
}

/// A motion-study view uses a different placement just like a joint pose, so a centre line cannot
/// be attached to it or moved there through a view edit.
#[test]
fn centre_annotations_refuse_a_motion_study_view() {
    let (mut s, designed, _) = hinge_pair();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "motion.study", json!({"name": "Open", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 90]]}]}));
    run(&mut s, "drawing.open", drawing);
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let posed = run(
        &mut s,
        "drawing.view.base",
        json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [250, 150], "pose": {"study": "Open", "step": 4}}),
    )["view"]
        .clone();
    let line = |view| json!({"view": view, "a": [0, 0, 0], "b": [40, 0, 0], "overshoot_mm": 2.0});
    let err = s.execute("drawing.center_line.add", &line(posed)).unwrap_err().to_string();
    assert!(err.contains("position of its own"), "{err}");
    run(&mut s, "drawing.center_line.add", line(json!(ids::encode(designed))));
    let err = s
        .execute("drawing.view.edit", &json!({"view": ids::encode(designed), "set": {"pose": {"study": "Open", "step": 4}}}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("centre annotations") && err.contains("position of its own"), "{err}");
}

#[test]
fn automatic_mark_inspection_explains_a_view_past_the_walk_limit() {
    let (mut s, sheet, front, _, _) = holed();
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    settled(&mut s, sheet);
    for level in 0..=MAX_PLACEMENT_DEPTH as u64 + 1 {
        nest(&mut s, level);
    }

    let shown = settled(&mut s, sheet);
    assert_eq!(shown.views.iter().find(|v| v.view == front).unwrap().status, Status::Placeholder(Unmeasured::PastWalkLimit));
    assert!(!shown.scene.groups.iter().any(|group| group.object == front && group.kind == ObjectKind::CentreMark));
    let failure = shown.annotation_failures.iter().find(|failure| failure.view == front).unwrap();
    assert!(failure.reason.contains("without a drawable view frame"), "{}", failure.reason);
    assert_eq!(shown.annotation_failures, built(&s, sheet).annotation_failures);
    let inspected = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view}));
    assert_eq!(inspected["enabled"], true);
    assert!(inspected["reason"].as_str().unwrap().contains("past_walk_limit"), "{inspected}");
}

#[test]
fn automatic_mark_scan_failure_is_reported_without_hiding_manual_annotations() {
    let (mut s, sheet, front, _, _) = holed();
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    let manual = run(&mut s, "drawing.center_mark.add", json!({"view": view, "edge": [56, 0, 10], "overshoot_mm": 2.0}));
    let manual = ids::decode(manual["mark"].as_str().unwrap()).unwrap();
    settled(&mut s, sheet);
    let frame = s.drawing_scenes.views.get(&front).unwrap().drawn.frame.unwrap();
    let d = s.drawing("test").unwrap().clone();
    let frames = BTreeMap::from([(front, (frame, Vec2::ZERO))]);
    let marks = marks::groups(&s, &d, &frames, Some(&Err(Unmeasured::NotPlaced)), &Default::default(), true);
    let record = sheet_of(&d, sheet).unwrap();
    let mut assembly = assemble_for_test(record, d.projection, &labels(record), &[], &[], std::iter::empty::<(u64, Vec2, Drawn)>()).unwrap();
    assembly.add_centre_annotations(marks);
    assert!(assembly.objects.iter().any(|(_, object)| object.object == manual));
    assert!(!assembly.objects.iter().any(|(_, object)| object.object == front));
    assert_eq!(assembly.annotation_failures.len(), 1);
    let failure = &assembly.annotation_failures[0];
    assert_eq!((failure.object, failure.view, failure.kind), (front, front, ObjectKind::CentreMark));
    assert!(failure.reason.contains("cannot scan shown bodies"));
}

#[test]
fn automatic_marks_skip_mesh_bodies_and_export_sheet_successfully() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 52, "base": [50, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"], "name": "Hole"}),
    );
    let mesh_solid = solidcraft_kernel::box_solid(cad_values::Vec3::new(120.0, 0.0, 0.0), cad_values::Vec3::new(140.0, 20.0, 20.0)).unwrap();
    let mesh = mesh_solid.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = (*s.doc).clone();
    doc.add_feature(
        solidcraft_doc::FeatureKind::MeshImport {
            file: "mesh.stl".into(),
            meshes: vec![solidcraft_doc::MeshData {
                name: "MeshBody".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
                color: None,
            }],
        },
        Some("ImportMesh"),
    )
    .unwrap();
    let (mut s, sheet, [front, _]) = front_and_top_of(Session::new(doc));
    let view = ids::encode(front);

    // Automatic centre marks enabled on the front view containing the solid hole and the mesh
    let set = run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    assert_eq!(set["enabled"], true);
    assert_eq!(set["changed"], true);
    assert!(set.get("reason").is_none());

    // Inspect confirms rule is enabled with no limit or mesh failure
    let inspected = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view}));
    assert_eq!(inspected["enabled"], true);
    assert!(inspected.get("reason").is_none());

    // Sheet scene succeeds without failing the sheet; mesh body is skipped, solid hole is marked
    let params = json!({"sheet": ids::encode(sheet)});
    let scene = run(&mut s, "drawing.scene", params.clone());
    assert!(scene.get("annotation_failures").is_none());
    let has_mark = scene["scene"]["groups"].as_array().unwrap().iter().any(|g| g["object"] == front && g["kind"] == "centre_mark");
    assert!(has_mark, "hole on solid body must receive automatic centre mark");

    // Sheet export succeeds without failing, outputting the centre mark in SVG
    let export = run(&mut s, "drawing.export", params);
    assert!(export.get("annotation_failures").is_none());
    let svg = export["svg"].as_str().unwrap();
    assert!(svg.contains("stroke-dasharray"), "SVG export must contain centre mark dashes for the hole");
}

#[test]
fn automatic_marks_omit_affected_view_on_excessive_edge_limits_while_drawing_unaffected_views() {
    let mut s = Session::default();
    let pin_reply = run(&mut s, "component.create", json!({"name": "Pin"}));
    let comp = pin_reply["component"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [0, 0, 0], "axis": "Y", "operation": "new"}));

    let single_reply = run(&mut s, "component.create", json!({"name": "Single", "parent": 0}));
    let single_occ = single_reply["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 30, "base": [0, 100, 0], "axis": "Y", "operation": "new"}));

    // Add 1024 occurrences of Pin (total 1025 occurrences of Pin = 2050 circular edges in front view > MAX_GROUP_EDGES 2048)
    let mut doc = (*s.doc).clone();
    for i in 1..1025 {
        doc.add_occurrence(
            comp,
            0,
            solidcraft_doc::rigid(cad_values::Vec3::new(i as f64 * 20.0, 0.0, 0.0), cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0),
        )
        .unwrap();
    }
    let mut s = Session::new(doc);

    let drawing = run(&mut s, "drawing.create", json!({}));
    let sheet = drawing["sheets"][0]["id"].clone();

    // View 1 (affected): shows all bodies, exceeding the 2048 limit
    let view1 = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1"}))["view"].clone();
    // View 2 (unaffected): isolated to only single_occ, well within limit
    let view2 = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1"}))["view"].clone();
    run(&mut s, "drawing.view.edit", json!({"view": view2, "set": {"source": {"occurrences": [[single_occ]]}}}));

    // Enable automatic marks on both views
    let set1 = run(&mut s, "drawing.auto_center_mark.set", json!({"view": view1, "enabled": true}));
    assert_eq!(set1["enabled"], true);
    assert!(set1["reason"].as_str().unwrap().contains("more than 2048 automatic-mark edges to group"));

    let set2 = run(&mut s, "drawing.auto_center_mark.set", json!({"view": view2, "enabled": true}));
    assert_eq!(set2["enabled"], true);
    assert!(set2.get("reason").is_none());

    // Inspect confirms the excessive limit reason on view1 and ok status on view2
    let inspect1 = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view1}));
    assert_eq!(inspect1["enabled"], true);
    assert!(inspect1["reason"].as_str().unwrap().contains("more than 2048 automatic-mark edges to group"));

    let inspect2 = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view2}));
    assert_eq!(inspect2["enabled"], true);
    assert!(inspect2.get("reason").is_none());

    // The entire sheet does not fail: drawing.scene succeeds
    let params = json!({"sheet": sheet});
    let scene = run(&mut s, "drawing.scene", params.clone());
    assert_eq!(scene["annotation_failures"].as_array().unwrap().len(), 1);
    let failure = &scene["annotation_failures"][0];
    assert_eq!(failure["view"], view1);
    assert_eq!(failure["kind"], "centre_mark");
    assert!(failure["reason"].as_str().unwrap().contains("more than 2048 automatic-mark edges to group"));

    // View 2's automatic mark is present in the scene, while View 1's mark is omitted
    let view1_id = ids::decode(view1.as_str().unwrap()).unwrap();
    let view2_id = ids::decode(view2.as_str().unwrap()).unwrap();
    let has_view1_mark = scene["scene"]["groups"].as_array().unwrap().iter().any(|g| g["object"] == view1_id && g["kind"] == "centre_mark");
    let has_view2_mark = scene["scene"]["groups"].as_array().unwrap().iter().any(|g| g["object"] == view2_id && g["kind"] == "centre_mark");
    assert!(!has_view1_mark, "affected view must have its automatic centre marks omitted");
    assert!(has_view2_mark, "unaffected view must have its automatic centre mark drawn in scene");

    // drawing.export succeeds rather than failing the sheet/export
    let export = run(&mut s, "drawing.export", params);
    assert_eq!(export["annotation_failures"].as_array().unwrap().len(), 1);
    let export_failure = &export["annotation_failures"][0];
    assert_eq!(export_failure["view"], view1);
    assert!(export_failure["reason"].as_str().unwrap().contains("more than 2048 automatic-mark edges to group"));
    let svg = export["svg"].as_str().unwrap();
    assert!(svg.contains("stroke-dasharray"), "export must contain automatic centre mark strokes for unaffected view");
}

/// A held deferred drawing keeps its view's accepted automatic marks, and the accepted failures,
/// until `drawing.update`, as `drawing.scene` lists it in `out_of_date`; `drawing.auto_center_mark.inspect`
/// reads the model as it is now. Once updated, both say the same, in both directions.
#[test]
fn automatic_mark_inspect_reads_the_model_now_while_a_held_sheet_keeps_its_accepted_marks() {
    const LIMIT: &str = "more than 2048 automatic-mark edges to group";
    let mut s = Session::default();
    let comp = run(&mut s, "component.create", json!({"name": "Pin"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [0, 0, 0], "axis": "Y", "operation": "new"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    let params = json!({"sheet": ids::encode(sheet)});
    let inspect = |s: &mut Session| run(s, "drawing.auto_center_mark.inspect", json!({"view": view}));
    let reopened_with = |s: &mut Session, occurrences: &dyn Fn(&mut Session)| {
        let drawing = ids::encode(s.open_drawing.unwrap());
        run(s, "drawing.close", json!({}));
        occurrences(s);
        run(s, "drawing.open", json!({"drawing": drawing}));
    };

    // Fresh, one pin: the marks are drawn, and neither the scene nor inspect reports a reason.
    assert!(run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true})).get("reason").is_none());
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    extract(&mut s, sheet).unwrap();
    run(&mut s, "drawing.update", json!({}));
    let accepted = settled(&mut s, sheet);
    let marks = automatic_scene_groups(&accepted.scene, front);
    assert!(!marks.is_empty() && accepted.annotation_failures.is_empty() && !accepted.stale.contains(&front));
    assert!(inspect(&mut s).get("reason").is_none());

    // The model moves on to more edges than a view groups: held, the sheet still shows the accepted
    // marks with no failure, though inspect already says why the model now has none.
    reopened_with(&mut s, &|s| {
        for i in 1..1025 {
            let at = cad_values::Vec3::new(f64::from(i) * 20.0, 0.0, 0.0);
            s.doc_mut().add_occurrence(comp, 0, solidcraft_doc::rigid(at, cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0)).unwrap();
        }
    });
    let held = settled(&mut s, sheet);
    assert!(held.stale.contains(&front));
    assert_eq!(automatic_scene_groups(&held.scene, front), marks);
    assert!(held.annotation_failures.is_empty());
    let shown = run(&mut s, "drawing.scene", params.clone());
    assert!(shown.get("annotation_failures").is_none(), "{shown}");
    assert!(shown["out_of_date"].as_array().unwrap().contains(&json!(view)), "{shown}");
    let held_check = run(&mut s, "drawing.check", params.clone());
    assert!(
        !held_check["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "failed" && f["object"]["id"] == view && f["why"].as_str().unwrap().contains(LIMIT)),
        "{held_check}"
    );
    let now = inspect(&mut s);
    assert!(now["reason"].as_str().unwrap().contains(LIMIT), "{now}");

    // Updated: the sheet reports the failure inspect reported, with the view as its object, and
    // draws no automatic mark.
    run(&mut s, "drawing.update", json!({}));
    let fresh = run(&mut s, "drawing.scene", params.clone());
    assert!(fresh.get("out_of_date").is_none(), "{fresh}");
    let failures = fresh["annotation_failures"].as_array().unwrap();
    assert_eq!(failures.len(), 1, "{fresh}");
    assert_eq!((&failures[0]["object"], &failures[0]["view"], &failures[0]["kind"]), (&json!(view), &json!(view), &json!("centre_mark")));
    assert_eq!(failures[0]["reason"], inspect(&mut s)["reason"]);
    let fresh_check = run(&mut s, "drawing.check", params.clone());
    assert!(
        fresh_check["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "failed"
            && f["object"]["kind"] == "view"
            && f["object"]["id"] == view
            && f["why"].as_str().unwrap().contains(LIMIT)),
        "{fresh_check}"
    );
    let drawn = settled(&mut s, sheet);
    assert!(automatic_scene_groups(&drawn.scene, front).is_empty() && !drawn.stale.contains(&front));
    assert_eq!(drawn.annotation_failures.len(), 1);

    // The model recovers: held, the sheet keeps the accepted failure and no marks, and inspect
    // already has no reason; updated, the marks are back as they were and the failure is gone.
    reopened_with(&mut s, &|s| s.doc_mut().occurrences.truncate(1));
    let held = settled(&mut s, sheet);
    assert!(held.stale.contains(&front));
    assert!(automatic_scene_groups(&held.scene, front).is_empty());
    assert_eq!(held.annotation_failures, drawn.annotation_failures);
    let held_check = run(&mut s, "drawing.check", params.clone());
    assert!(
        held_check["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "failed"
            && f["object"]["kind"] == "view"
            && f["object"]["id"] == view
            && f["why"].as_str().unwrap().contains(LIMIT)),
        "{held_check}"
    );
    assert!(inspect(&mut s).get("reason").is_none());
    run(&mut s, "drawing.update", json!({}));
    let recovered = settled(&mut s, sheet);
    assert!(!recovered.stale.contains(&front) && recovered.annotation_failures.is_empty());
    assert_eq!(automatic_scene_groups(&recovered.scene, front), marks);
}

/// A block with a cross hole as two occurrences of one component and an exploded view, Apart, that moves
/// the second: the session, the component, the first occurrence and Apart's id.
fn holed_pair() -> (Session, u64, u64, u64) {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Part"}));
    let (comp, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block", "operation": "new"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 52, "base": [50, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"]}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [150, 0, 0]}))["occurrence"].as_u64().unwrap();
    let apart =
        run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": second, "translate": [30, 0, 0]}]}))["view"].as_u64().unwrap();
    (s, comp, first, apart)
}

/// Changing sheet notes and an automatic rule independently keeps the accepted scene and the
/// one-shot export in agreement, including the notes introduced by drawings' note-field support.
#[test]
fn automatic_marks_and_notes_refresh_without_losing_each_other() {
    let (s, _, _, _) = holed_pair();
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let note = sheet_note(&mut s, sheet, [60.0, 40.0], json!("General note"));
    let field = view_note(&mut s, front, None, [0.0, -30.0], sheet_of_count());
    let block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block}));
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    let initial = settled(&mut s, sheet);
    let marks = automatic_scene_groups(&initial.scene, front);
    assert!(!marks.is_empty());
    assert_eq!(bytes(&initial.scene), bytes(&built(&s, sheet).scene));
    assert_eq!(text_and_tips(group_of(&initial.scene, field)).0, vec!["Sheet 1 of 1".to_string()]);
    let folder = crate::tests::Folder::new("auto-marks-and-logo");
    let path = folder.path("logo.png");
    let png =
        solidcraft_doc::canvas::base64_decode("iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR4nGP4z8AAQv8BD/kD/YURmXYAAAAASUVORK5CYII=")
            .unwrap();
    std::fs::write(&path, png).unwrap();
    run(&mut s, "drawing.title_block.logo", json!({"cell": "legal_owner", "file": path}));
    let with_logo = settled(&mut s, sheet);
    assert_eq!(automatic_scene_groups(&with_logo.scene, front), marks);
    assert!(
        with_logo
            .scene
            .groups
            .iter()
            .any(|group| group.kind == ObjectKind::TitleBlock && group.items.iter().any(|item| matches!(item, Item::Picture(_))))
    );
    assert_eq!(bytes(&with_logo.scene), bytes(&built(&s, sheet).scene));
    run(&mut s, "drawing.note.edit", json!({"note": ids::encode(note), "set": {"content": "Revised note"}}));
    let edited = settled(&mut s, sheet);
    assert_eq!(automatic_scene_groups(&edited.scene, front), marks);
    assert_eq!(text_and_tips(group_of(&edited.scene, note)).0, vec!["Revised note".to_string()]);
    assert_eq!(bytes(&edited.scene), bytes(&built(&s, sheet).scene));
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": false}));
    let disabled = settled(&mut s, sheet);
    assert!(automatic_scene_groups(&disabled.scene, front).is_empty());
    assert_eq!(text_and_tips(group_of(&disabled.scene, note)).0, vec!["Revised note".to_string()]);
    assert_eq!(bytes(&disabled.scene), bytes(&built(&s, sheet).scene));
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    assert_eq!(automatic_scene_groups(&settled(&mut s, sheet).scene, front), marks);
}

/// Automatic centre marks read the assembled placements, so an exploded view can't have them yet: the
/// rule can't be enabled and no edge excluded there, and a view edit can't make a view exploded while
/// its rule is on, each changing nothing. What a saved file holds is cleaned up, though: disabling
/// and including an exclusion are allowed, and until then the view draws no mark, says why in the
/// scene, the export's failures and inspect, and leaves the other views as they were.
#[test]
fn automatic_marks_on_configuration_views_are_refused_held_and_inspected() {
    let (mut s, sheet, [front, _], row) = configured_front_and_top();
    in_the_model(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 52, "base": [50, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"]}),
    );
    let dimension = top_edge(&mut s, front);
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    let accepted = settled(&mut s, sheet);
    let marks = automatic_scene_groups(&accepted.scene, front);
    assert!(!marks.is_empty());
    let before = s.drawing("test").unwrap().clone();
    let error = s.execute("drawing.view.edit", &json!({"view": view, "set": {"configuration": "Long"}})).unwrap_err().to_string();
    assert!(error.contains("configuration of its own with automatic centre marks enabled"), "{error}");
    assert_eq!(s.drawing("test").unwrap(), &before);

    // A saved rule on another configuration cannot scan the active design's geometry.
    let mut d = (*before).clone();
    Arc::make_mut(d.views.iter_mut().find(|record| record.id == front).unwrap()).settings.configuration =
        Some(solidcraft_doc::drawing_view::ViewConfiguration::Row(row));
    s.doc_mut().put_drawing(Arc::new(d));
    let pending = extract(&mut s, sheet).unwrap();
    assert_eq!(automatic_scene_groups(&pending.scene, front), marks);
    let shown = settled(&mut s, sheet);
    assert!(automatic_scene_groups(&shown.scene, front).is_empty());
    let failure = shown.annotation_failures.iter().find(|failure| failure.object == front).unwrap();
    assert!(failure.reason.contains("configuration of its own"), "{}", failure.reason);
    assert!(shown.dimensions.iter().any(|state| state.dimension == dimension && state.drawn));
    assert_eq!(bytes(&shown.scene), bytes(&built(&s, sheet).scene));
    let inspected = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view}));
    assert_eq!(inspected["reason"], json!(failure.reason));
    let error = s.execute("drawing.auto_center_mark.exclude", &json!({"view": view, "edge": [56, 0, 10]})).unwrap_err().to_string();
    assert!(error.contains("configuration of its own"), "{error}");

    // Disabling repairs the saved rule; enabling it again must still refuse this view.
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": false}));
    let error = s.execute("drawing.auto_center_mark.set", &json!({"view": view, "enabled": true})).unwrap_err().to_string();
    assert!(error.contains("configuration of its own"), "{error}");
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "active"}}));
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    let restored = settled(&mut s, sheet);
    assert!(restored.annotation_failures.is_empty());
    assert_eq!(automatic_scene_groups(&restored.scene, front), marks);
}

#[test]
fn automatic_marks_on_an_exploded_view_are_refused_held_and_inspected() {
    let (s, _, first, apart) = holed_pair();
    let (mut s, sheet, [front, top]) = front_and_top_of(s);
    let (front_id, top_id) = (ids::encode(front), ids::encode(top));
    let edge = json!({"point": [56, 0, 10], "path": [first]});
    let unchanged = |s: &mut Session, cmd: &str, params: Value, says: &str| {
        let (record, steps) = (s.drawing("test").unwrap().clone(), s.undo.len());
        let error = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(error.contains(says), "{error}");
        assert_eq!((s.drawing("test").unwrap().clone(), s.undo.len()), (record, steps));
    };

    // A rule on: exploding its view, or a follower's, is refused; the view keeps its marks.
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": front_id, "enabled": true}));
    unchanged(&mut s, "drawing.view.edit", json!({"view": front_id, "set": {"exploded": apart}}), "automatic centre marks enabled");
    let marks = automatic_scene_groups(&settled(&mut s, sheet).scene, front);
    assert!(!marks.is_empty());

    // An exploded view can't enable a rule, whatever it is asked, and keeps the choice it had.
    run(&mut s, "drawing.view.edit", json!({"view": top_id, "set": {"exploded": apart}}));
    unchanged(&mut s, "drawing.auto_center_mark.set", json!({"view": top_id, "enabled": true}), "automatic centre marks on an exploded view");
    assert_eq!(run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": top_id}))["enabled"], false);
    // Disabling what isn't on is no change, and no refusal.
    assert_eq!(run(&mut s, "drawing.auto_center_mark.set", json!({"view": top_id, "enabled": false}))["changed"], false);

    // As a saved file holds it: a rule, and an exclusion, on a view that draws an exploded view.
    let kept = run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": front_id, "edge": edge}));
    let reference = kept["exclusions"][0]["reference"].clone();
    run(&mut s, "edit.undo", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let record = d.views.iter_mut().find(|view| view.id == top).unwrap();
    let rule = solidcraft_doc::drawing::view::AutoMarks { exclude: vec![serde_json::from_value(reference.clone()).unwrap()], kinds: None };
    Arc::make_mut(record).centre_marks = Some(rule);
    s.doc_mut().put_drawing(Arc::new(d));

    let shown = settled(&mut s, sheet);
    let once = built(&s, sheet);
    assert_eq!(bytes(&shown.scene), bytes(&once.scene));
    assert_eq!(shown.annotation_failures, once.annotation_failures);
    assert!(automatic_scene_groups(&shown.scene, top).is_empty());
    assert_eq!(automatic_scene_groups(&shown.scene, front), marks, "the other view is as it was");
    assert_eq!(shown.annotation_failures.len(), 1, "{:?}", shown.annotation_failures);
    let failure = &shown.annotation_failures[0];
    assert_eq!((failure.object, failure.view, failure.kind), (top, top, ObjectKind::CentreMark));
    assert!(failure.reason.contains("exploded view"), "{}", failure.reason);
    let scene = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    assert_eq!(scene["annotation_failures"][0]["view"], json!(top_id), "{scene}");
    let inspected = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": top_id}));
    assert_eq!(inspected["enabled"], true);
    assert_eq!(inspected["reason"], json!(failure.reason), "{inspected}");

    // Excluding is refused there, and the saved exclusion can still be included again, then the rule
    // turned off: each one undo step, after which the view draws with no failure.
    unchanged(
        &mut s,
        "drawing.auto_center_mark.exclude",
        json!({"view": top_id, "edge": edge}),
        "an automatic centre mark exclusion on an exploded view",
    );
    let included = run(&mut s, "drawing.auto_center_mark.include", json!({"view": top_id, "reference": reference}));
    assert_eq!((included["changed"].clone(), included["exclusions"].as_array().unwrap().len()), (json!(true), 0));
    let off = run(&mut s, "drawing.auto_center_mark.set", json!({"view": top_id, "enabled": false}));
    assert_eq!((off["changed"].clone(), off["enabled"].clone(), off.get("reason")), (json!(true), json!(false), None));
    let clean = settled(&mut s, sheet);
    assert!(clean.annotation_failures.is_empty());
    assert_eq!(automatic_scene_groups(&clean.scene, front), marks);
}

/// A deferred drawing holds what it last accepted: a saved rule that now sits on an exploded view
/// keeps its view's accepted marks, and no failure, with the view out of date, while inspect already
/// says why the view has none; `drawing.update` then reports the failure and draws no mark, and
/// turning the rule off clears it.
#[test]
fn a_held_view_keeps_its_accepted_marks_when_a_saved_rule_lands_on_an_exploded_view() {
    let (s, comp, _, apart) = holed_pair();
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    let params = json!({"sheet": ids::encode(sheet)});
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    extract(&mut s, sheet).unwrap();
    run(&mut s, "drawing.update", json!({}));
    let accepted = settled(&mut s, sheet);
    let marks = automatic_scene_groups(&accepted.scene, front);
    assert!(!marks.is_empty() && accepted.annotation_failures.is_empty() && !accepted.stale.contains(&front));

    // The model moves on while the drawing is closed, and the file's view now draws Apart.
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let at = cad_values::Vec3::new(500.0, 0.0, 0.0);
    s.doc_mut().add_occurrence(comp, 0, solidcraft_doc::rigid(at, cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0)).unwrap();
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let record = d.views.iter_mut().find(|v| v.id == front).unwrap();
    Arc::make_mut(record).settings.exploded = Some(Exploded::View(apart));
    s.doc_mut().put_drawing(Arc::new(d));

    let held = settled(&mut s, sheet);
    assert!(held.stale.contains(&front));
    assert_eq!(automatic_scene_groups(&held.scene, front), marks, "the accepted marks stay with the view they were drawn for");
    assert!(held.annotation_failures.is_empty());
    let shown = run(&mut s, "drawing.scene", params.clone());
    assert!(shown.get("annotation_failures").is_none(), "{shown}");
    assert!(shown["out_of_date"].as_array().unwrap().contains(&json!(view)), "{shown}");
    let now = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view}));
    assert!(now["reason"].as_str().unwrap().contains("exploded view"), "{now}");

    run(&mut s, "drawing.update", json!({}));
    let fresh = run(&mut s, "drawing.scene", params);
    let failures = fresh["annotation_failures"].as_array().unwrap();
    assert_eq!(failures.len(), 1, "{fresh}");
    assert_eq!((&failures[0]["object"], &failures[0]["view"]), (&json!(view), &json!(view)));
    assert_eq!(failures[0]["reason"], run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view}))["reason"]);
    let drawn = settled(&mut s, sheet);
    assert!(automatic_scene_groups(&drawn.scene, front).is_empty() && !drawn.stale.contains(&front));

    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": false}));
    run(&mut s, "drawing.update", json!({}));
    assert!(settled(&mut s, sheet).annotation_failures.is_empty());
}

/// A saved rule on an exploded placeholder is reported in the accepted frame, including export.
/// Until update, a deferred sheet retains the marks from its previous assembled frame.
#[test]
fn automatic_rule_on_exploded_placeholder_reports_its_accepted_failure() {
    let (s, _, first, apart) = holed_pair();
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    let params = json!({"sheet": ids::encode(sheet)});
    let line = run(&mut s, "drawing.center_line.add", json!({"view": view, "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}));
    let line = ids::decode(line["line"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    extract(&mut s, sheet).unwrap();
    run(&mut s, "drawing.update", json!({}));
    let accepted = settled(&mut s, sheet);
    let marks = automatic_scene_groups(&accepted.scene, front);
    assert!(!marks.is_empty());
    assert!(accepted.annotation_failures.is_empty());

    // Simulate a saved rule on an exploded view with no selected occurrence to draw.
    let mut d = (**s.drawing("test").unwrap()).clone();
    let record = d.views.iter_mut().find(|v| v.id == front).unwrap();
    let record = Arc::make_mut(record);
    record.settings.exploded = Some(Exploded::View(apart));
    record.settings.occurrences = Some(vec![vec![first]].into());
    record.settings.hide = Some(vec![vec![first]].into());
    s.doc_mut().put_drawing(Arc::new(d));
    let held = settled(&mut s, sheet);
    assert!(held.stale.contains(&front));
    assert_eq!(automatic_scene_groups(&held.scene, front), marks);
    assert!(held.annotation_failures.is_empty());
    let held_export = run(&mut s, "drawing.export", params.clone());
    assert!(held_export.get("annotation_failures").is_none(), "{held_export}");
    let held_check = run(&mut s, "drawing.check", params.clone());
    assert!(!held_check["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "failed" && f["object"]["id"] == view), "{held_check}");

    run(&mut s, "drawing.update", json!({}));
    let drawn = settled(&mut s, sheet);
    assert!(matches!(drawn.views.iter().find(|v| v.view == front).unwrap().status, Status::Placeholder(_)));
    assert!(automatic_scene_groups(&drawn.scene, front).is_empty());
    let failures: Vec<_> = drawn.annotation_failures.iter().filter(|f| f.view == front).collect();
    assert_eq!(failures.len(), 2, "{failures:?}");
    let automatic = failures.iter().find(|f| f.object == front).unwrap();
    let manual = failures.iter().find(|f| f.object == line).unwrap();
    assert!(automatic.reason.contains("exploded view"), "{}", automatic.reason);
    assert!(manual.reason.contains("exploded view"), "{}", manual.reason);
    let check = run(&mut s, "drawing.check", params.clone());
    let findings = check["findings"].as_array().unwrap();
    assert!(
        findings.iter().any(|f| f["kind"] == "failed"
            && f["object"]["kind"] == "view"
            && f["object"]["id"] == view
            && f["why"].as_str().unwrap().contains("automatic centre marks")),
        "{check}"
    );
    assert!(
        findings.iter().any(|f| f["kind"] == "failed" && f["object"]["kind"] == "centre_line" && f["object"]["id"] == ids::encode(line)),
        "{check}"
    );
    assert!(!findings.iter().any(|f| f["kind"] == "failed" && f["object"]["kind"] == "centre_mark" && f["object"]["id"] == view), "{check}");
    let scene = run(&mut s, "drawing.scene", params.clone());
    let export = run(&mut s, "drawing.export", params);
    assert_eq!(scene["annotation_failures"], export["annotation_failures"]);
    assert_eq!(built(&s, sheet).annotation_failures, drawn.annotation_failures);
}

/// A generated mark that crosses the paper is checked as the view's annotation, including while
/// a deferred sheet retains the accepted mark after the model and its rule have changed.
#[test]
fn automatic_mark_off_paper_is_checked_as_last_shown() {
    let (mut s, sheet, front, _, _) = holed();
    let view = ids::encode(front);
    let params = json!({"sheet": ids::encode(sheet)});
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    let initial = settled(&mut s, sheet);
    let marks = automatic_scene_groups(&initial.scene, front);
    assert!(!marks.is_empty());
    // The initial view is centred at x=150. Move its leftmost actual mark one millimetre past
    // the paper edge, without relying on the model's frame or on a particular hole radius.
    let left = marks.iter().map(|group| reach(group).0.x).fold(f64::INFINITY, f64::min);
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"place": {"at": [149.0 - left, 150.0]}}}));
    let placed = settled(&mut s, sheet);
    let marks = automatic_scene_groups(&placed.scene, front);
    assert!(marks.iter().any(|group| reach(group).0.x < 0.0));
    let scene = run(&mut s, "drawing.scene", params.clone());
    assert!(!scene["objects"].as_array().unwrap().iter().any(|object| object["kind"] == "centre_mark"));
    let check = |s: &mut Session| run(s, "drawing.check", params.clone());
    let automatic_off = |reply: &Value| {
        reply["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| {
                f["kind"] == "outside_sheet"
                    && f["object"]["kind"] == "view"
                    && f["object"]["id"] == view
                    && f["why"].as_str().unwrap().contains("automatic centre marks")
            })
            .count()
    };
    assert_eq!(automatic_off(&check(&mut s)), 1);

    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let accepted = settled(&mut s, sheet);
    assert_eq!(automatic_scene_groups(&accepted.scene, front), marks);
    in_the_model(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "operation": "new", "body_name": "Extra"}),
    );
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": false}));
    let held = settled(&mut s, sheet);
    assert!(held.stale.contains(&front));
    assert_eq!(automatic_scene_groups(&held.scene, front), marks);
    assert_eq!(automatic_off(&check(&mut s)), 1);
    run(&mut s, "drawing.update", json!({}));
    let updated = settled(&mut s, sheet);
    assert!(automatic_scene_groups(&updated.scene, front).is_empty());
    assert_eq!(automatic_off(&check(&mut s)), 0);
}

/// Posed views cannot scan the design's placement. A file can still hold a rule and a manual
/// annotation on one: its deferred accepted frame is retained until its placeholder is updated.
#[test]
fn automatic_rule_on_posed_placeholder_is_refused_and_reports_accepted_failure() {
    let (mut s, view, _) = hinge_pair();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let view_id = ids::encode(view);
    let params = json!({"sheet": ids::encode(sheet)});
    let other =
        run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [260, 150]}))["view"]
            .clone();
    run(&mut s, "drawing.view.edit", json!({"view": other, "set": {"pose": [{"joint": "Hinge", "values": [90]}]}}));
    let err = s.execute("drawing.auto_center_mark.set", &json!({"view": other, "enabled": true})).unwrap_err().to_string();
    assert!(err.contains("position of its own"), "{err}");
    let line = run(&mut s, "drawing.center_line.add", json!({"view": view_id, "a": [0, 0, 0], "b": [40, 0, 0], "overshoot_mm": 2.0}))["line"].clone();
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view_id, "enabled": true}));
    let err =
        s.execute("drawing.view.edit", &json!({"view": view_id, "set": {"pose": [{"joint": "Hinge", "values": [90]}]}})).unwrap_err().to_string();
    assert!(err.contains("position of its own"), "{err}");
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let accepted = settled(&mut s, sheet);
    assert!(accepted.annotation_failures.is_empty());
    let line_id = ids::decode(line.as_str().unwrap()).unwrap();
    assert!(accepted.scene.groups.iter().any(|group| group.object == line_id));
    let leaf = s.doc.occurrences.iter().find(|o| o.name.starts_with("Leaf")).unwrap().id;
    let mut d = (**s.drawing("test").unwrap()).clone();
    let posed = d.views.iter().find(|v| ids::encode(v.id) == other.as_str().unwrap()).unwrap().settings.pose.clone();
    let record = Arc::make_mut(d.views.iter_mut().find(|v| v.id == view).unwrap());
    record.settings.pose = posed;
    record.settings.occurrences = Some(vec![vec![leaf]].into());
    record.settings.hide = Some(vec![vec![leaf]].into());
    s.doc_mut().put_drawing(Arc::new(d));
    let held = settled(&mut s, sheet);
    assert!(held.stale.contains(&view));
    assert!(held.annotation_failures.is_empty());
    assert!(held.scene.groups.iter().any(|group| group.object == line_id));
    let inspect = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view_id}));
    assert!(inspect["reason"].as_str().unwrap().contains("position of its own"), "{inspect}");
    run(&mut s, "drawing.update", json!({}));
    let fresh = settled(&mut s, sheet);
    assert!(matches!(fresh.views.iter().find(|v| v.view == view).unwrap().status, Status::Placeholder(_)));
    assert_eq!(fresh.annotation_failures, built(&s, sheet).annotation_failures);
    assert!(fresh.annotation_failures.iter().any(|f| f.object == view && f.reason.contains("position of its own")));
    assert!(fresh.annotation_failures.iter().any(|f| f.object == line_id && f.reason.contains("position of its own")));
    let check = run(&mut s, "drawing.check", params.clone());
    assert!(
        check["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "failed"
            && f["object"]["kind"] == "view"
            && f["object"]["id"] == view_id
            && f["why"].as_str().unwrap().contains("automatic centre marks")),
        "{check}"
    );
    assert!(
        check["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "failed" && f["object"]["kind"] == "centre_line" && f["object"]["id"] == line),
        "{check}"
    );
    let scene = run(&mut s, "drawing.scene", params.clone());
    let export = run(&mut s, "drawing.export", params);
    assert_eq!(scene["annotation_failures"], export["annotation_failures"]);
}

/// A view placed apart from its projection place has its label above it (#13044): a group of its
/// own kind, painted with the views' annotations, its box over the view's boundary and centred on it,
/// and its state on the view. Moved, it sits at its offset from the view's centre and goes where the
/// view goes; hidden, it isn't drawn. `build` and the provider give the same bytes.
#[test]
fn a_views_label_sits_above_it_and_moves_with_it() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let edit = |s: &mut Session, set: Value| run(s, "drawing.view.edit", json!({"view": ids::encode(top), "set": set}));
    edit(&mut s, json!({"place": {"at": [300.0, 220.0]}}));
    let label_box = |shown: &SheetScene| shown.objects.iter().find(|o| o.kind == ObjectKind::ViewLabel).map(|o| (o.object, o.bounds_mm));
    let shown = built(&s, sheet);
    let (object, bounds) = label_box(&shown).unwrap();
    let boundary = shown.objects.iter().find(|o| o.kind == ObjectKind::View && o.object == top).and_then(|o| o.boundary_mm).unwrap();
    assert_eq!(object, top);
    assert!(bounds.min.y > boundary.max.y && (bounds.center().x - boundary.center().x).abs() < 1.0, "{bounds:?} over {boundary:?}");
    let kinds: Vec<ObjectKind> = shown.scene.groups.iter().map(|g| g.kind).collect();
    assert_eq!(kinds.last(), Some(&ObjectKind::ViewLabel), "after the views");
    let state = |shown: &SheetScene, id: u64| shown.views.iter().find(|v| v.view == id).unwrap().label.clone();
    assert_eq!((state(&shown, top), state(&shown, front)), (Some(LabelState { drawn: true, why: None }), None));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&shown.scene));
    edit(&mut s, json!({"label": {"offset": [0.0, -40.0]}}));
    assert!(label_box(&built(&s, sheet)).unwrap().1.center().dist(Vec2::new(300.0, 180.0)) < 1.0);
    edit(&mut s, json!({"place": {"at": [250.0, 220.0]}}));
    assert!(label_box(&built(&s, sheet)).unwrap().1.center().dist(Vec2::new(250.0, 180.0)) < 1.0, "with its view");
    edit(&mut s, json!({"label": {"shown": false}}));
    let hidden = built(&s, sheet);
    assert_eq!((label_box(&hidden), state(&hidden, top)), (None, None));
}

/// View and detail labels follow the drawing's drafting standard: 5.0 mm on ISO A-size sheets
/// (ISO 3098-2, >= 3.5 mm) and 6.0 mm on ASME sheets (ASME Y14.2-2014 Table 1, >= 6 mm / 0.24 in),
/// and the cached sheet provider updates when the sheet switches between ISO and ASME.
#[test]
fn view_label_height_follows_the_drawings_drafting_standard() {
    let cap_heights = |scene: &Scene| -> Vec<(String, f64)> {
        scene
            .groups
            .iter()
            .filter(|g| g.kind == ObjectKind::ViewLabel)
            .flat_map(|g| {
                g.items.iter().filter_map(|item| match item {
                    Item::Text(run) => {
                        let font = scene.fonts.iter().find(|f| f.id == run.font)?;
                        Some((run.text.clone(), f64::from(font.metrics.cap_height) * run.scale))
                    }
                    _ => None,
                })
            })
            .collect()
    };

    let (mut s, sheet, [front, top]) = front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"place": {"at": [300.0, 220.0]}}}));
    run(
        &mut s,
        "drawing.view.detail",
        json!({
            "parent": ids::encode(front),
            "boundary": {"circle": {"centre": [5.0, 5.0], "radius": 8.0}},
            "place": {"at": [180.0, 120.0]},
            "scale": "2:1",
        }),
    );

    // ISO A3 sheet: 5.0 mm capitals.
    let iso_scene = built(&s, sheet).scene;
    let iso_caps = cap_heights(&iso_scene);
    assert!(iso_caps.len() >= 2, "{iso_caps:?}");
    for (text, cap) in &iso_caps {
        assert!((cap - 5.0).abs() < 1e-6, "ISO label `{text}` expected 5.0 mm, got {cap}");
    }
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&iso_scene));

    // Switch sheet to ANSI B (ASME Y14.2-2014 Table 1): 6.0 mm capitals for both view and detail labels.
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "size": {"standard": "ansi_b"}}));
    let asme_scene = built(&s, sheet).scene;
    let asme_caps = cap_heights(&asme_scene);
    assert!(asme_caps.len() >= 2, "{asme_caps:?}");
    for (text, cap) in &asme_caps {
        assert!((cap - 6.0).abs() < 1e-6, "ASME label `{text}` expected 6.0 mm, got {cap}");
    }
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&asme_scene));

    // An explicit standard choice overrides the sheet-size default.
    run(&mut s, "drawing.gdt.standard", json!({"standard": "iso"}));
    let explicit_iso = built(&s, sheet).scene;
    for (text, cap) in cap_heights(&explicit_iso) {
        assert!((cap - 5.0).abs() < 1e-6, "explicit ISO label `{text}` expected 5.0 mm, got {cap}");
    }
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&explicit_iso));
}

fn cached_sketch_group(scene: &Scene, id: u64) -> &Group {
    scene.groups.iter().find(|group| group.kind == ObjectKind::Sketch && group.object == id).unwrap()
}

#[test]
fn sheet_sketch_provider_extract_is_read_only_and_steps_one_sketch_at_a_time() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    let model_sketch = s.active_sketch.unwrap();
    let line = run(&mut s, "sketch.line", json!({"points":[[0,0],[40,0]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5}));
    let drawing = run(&mut s, "drawing.create", json!({}));
    let first = run(&mut s, "drawing.sketch.create", json!({"owner":drawing["sheets"][0]["id"]}));
    let first = ids::decode(first["sketch"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    run(&mut s, "sketch.line", json!({"points":[[15,10],[55,10]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    let second = run(&mut s, "drawing.sketch.create", json!({"owner":ids::encode(sheet)}));
    let second = ids::decode(second["sketch"].as_str().unwrap()).unwrap();
    run(&mut s, "sketch.line", json!({"points":[[20,30],[60,30]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    s.model_focus = true;
    run(&mut s, "sketch.edit", json!({"sketch":model_sketch}));
    run(&mut s, "sketch.drag", json!({"entity":format!("{line}.end"),"from":[40,0],"to":[45,3],"live":true}));
    assert!(s.model.is_stale(), "the source model has an unfinished live gesture");
    assert_eq!(s.active_sketch, Some(model_sketch));
    assert!(s.active_sheet_sketch.is_none(), "the fixture keeps exactly one active editor");
    assert_eq!(s.open_drawing, Some(ids::decode(drawing["id"].as_str().unwrap()).unwrap()), "Model focus retains the Drawing receiver");
    let doc = s.doc.clone();
    let model = s.model.state();
    let history = (s.undo.len(), s.redo.len(), s.evaluations, s.revision);
    let mut order = vec![first, second];
    order.sort_unstable();
    let initial = extract(&mut s, sheet).unwrap();
    assert_eq!(initial.stale_sketches, order);
    assert!(initial.sketches.is_empty() && initial.scene.groups.iter().all(|group| group.kind != ObjectKind::Sketch));
    assert_eq!((s.drawing_scenes.sketch_solves, s.drawing_scenes.projections), (0, 0));
    assert!(step(&mut s));
    let one = extract(&mut s, sheet).unwrap();
    assert_eq!(one.stale_sketches, [order[1]]);
    assert_eq!(one.sketches.iter().map(|state| state.sketch).collect::<Vec<_>>(), [order[0]]);
    assert_eq!(s.drawing_scenes.sketch_solves, 1);
    assert!(!step(&mut s));
    let complete = extract(&mut s, sheet).unwrap();
    assert!(complete.stale_sketches.is_empty() && complete.stale.is_empty());
    assert_eq!(
        complete.sketches.iter().map(|state| (state.sketch, state.status.name())).collect::<Vec<_>>(),
        order.iter().map(|id| (*id, "drawn")).collect::<Vec<_>>()
    );
    assert_eq!(bytes(&complete.scene), bytes(&built(&s, sheet).scene));
    let again = extract(&mut s, sheet).unwrap();
    assert!(Arc::ptr_eq(&again.scene, &complete.scene) && again.generation == complete.generation);
    assert!(!step(&mut s));
    assert_eq!((s.drawing_scenes.sketch_solves, s.drawing_scenes.projections), (2, 0));
    assert!(Arc::ptr_eq(&doc, &s.doc) && Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!((s.undo.len(), s.redo.len(), s.evaluations, s.revision), history);
    // The model sketch is entered after the sheet sketches here, so nothing finished it: the
    // extracts ran with its live gesture still open.
    assert!(s.model.is_stale() && s.active_sketch == Some(model_sketch));
}

#[test]
fn sheet_sketch_provider_source_key_reads_parameters_feature_inputs_and_units_without_model_evaluation() {
    let (mut s, drawing, id) = stroke_editor();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    // This unitless ratio depends on document length defaults while its ParamDef stays the same:
    // (2 inches + 1 mm) / 1 mm = 51.8; in a millimetre design it is 3.
    s.doc_mut().set_param("Ratio", "(2 + 1 mm) / 1 mm", Some(""), None).unwrap();
    let feature = s.doc.features.iter().find(|feature| !feature.param_names.is_empty()).unwrap();
    let feature_id = feature.id;
    let feature_param = feature.param_names[0].clone();
    assert!(s.doc.params.iter().all(|param| param.name != feature_param));
    run(&mut s, "sketch.line", json!({"points":[["Inset + 5","10"],["Inset + 20","10"]],"infer":false}));
    run(&mut s, "sketch.line", json!({"points":[[format!("{feature_param} + 5"),"20"],[format!("{feature_param} + 20"),"20"]],"infer":false}));
    run(&mut s, "sketch.line", json!({"points":[["Ratio * 1 mm","30"],["Ratio * 1 mm + 10 mm","30"]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    let record = s.drawing("test").unwrap().sheet_sketch(id).unwrap().clone();
    let owner = s.drawing("test").unwrap().clone();
    let model = s.model.state();
    let history = (s.undo.len(), s.redo.len(), s.evaluations, s.revision);
    let was_stale = s.model.is_stale();
    let positions = |scene: &Scene| cached_sketch_group(scene, id).items.iter().map(|item| stroke_path(item).0[0].start().x).collect::<Vec<_>>();
    let mut previous = settled(&mut s, sheet);
    assert_eq!(positions(&previous.scene), [30.4, 45.0, 51.8]);
    for stage in 0..3 {
        match stage {
            0 => s.doc_mut().set_param("Inset", "2 in", Some("in"), None).unwrap(),
            1 => {
                let params = s.doc.params.clone();
                let feature = s.doc_mut().features.iter_mut().find(|feature| feature.id == feature_id).unwrap();
                let (_, expression, _) = feature.kind.inputs_mut().into_iter().next().unwrap();
                *expression = "60".into();
                assert_eq!(s.doc.params, params, "named feature inputs are not stored in doc.params");
            }
            _ => {
                let defs = s.doc.param_defs();
                s.doc_mut().units = "mm".into();
                assert_eq!(s.doc.param_defs(), defs, "this change needs the separate document-unit key");
            }
        }
        assert!(Arc::ptr_eq(s.doc.drawing(drawing).unwrap(), &owner));
        assert!(Arc::ptr_eq(s.doc.drawing(drawing).unwrap().sheet_sketch(id).unwrap(), &record));
        let doc = s.doc.clone();
        let count = s.drawing_scenes.sketch_solves;
        let pending = extract(&mut s, sheet).unwrap();
        assert_eq!(pending.stale_sketches, [id]);
        assert!(Arc::ptr_eq(&pending.scene, &previous.scene) && pending.generation == previous.generation);
        assert_eq!(s.drawing_scenes.sketch_solves, count, "extract only records stale work");
        assert!(!step(&mut s));
        previous = extract(&mut s, sheet).unwrap();
        assert!(previous.stale_sketches.is_empty());
        assert_eq!(s.drawing_scenes.sketch_solves, count + 1);
        assert_eq!(bytes(&previous.scene), bytes(&built(&s, sheet).scene));
        let expected = match stage {
            0 => [55.8, 45.0, 51.8],
            1 => [55.8, 65.0, 51.8],
            _ => [55.8, 65.0, 3.0],
        };
        for (actual, expected) in positions(&previous.scene).iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-9, "stage {stage}: {actual} != {expected}");
        }
        assert!(Arc::ptr_eq(&doc, &s.doc) && Arc::ptr_eq(&model, &s.model.state()));
        assert_eq!((s.undo.len(), s.redo.len(), s.evaluations, s.revision), history);
        assert_eq!(s.drawing_scenes.projections, 0);
        assert_eq!(s.model.is_stale(), was_stale, "paper resolution preserves the source model's evaluation state");
    }
}

#[test]
fn sheet_sketch_provider_keeps_mixed_paper_order_and_reuses_view_moves_and_editor_state() {
    let mut design = Session::default();
    run(&mut design, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"}));
    run(&mut design, "document.units", json!({"units":"in"}));
    let (mut s, sheet, [front, top]) = front_and_top_of(design);
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(top),"set":{"scale":"1:4"}}));
    let made = run(&mut s, "drawing.sketch.create", json!({"owner":ids::encode(sheet)}));
    let id = ids::decode(made["sketch"].as_str().unwrap()).unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[15,10],"p1":[55,30]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = settled(&mut s, sheet);
    let expected = built(&s, sheet);
    assert_eq!(bytes(&before.scene), bytes(&expected.scene));
    let mut views = [front, top];
    views.sort_unstable();
    assert_eq!(
        before.scene.groups.iter().skip(3).map(|group| (group.object, group.kind)).collect::<Vec<_>>(),
        [(views[0], ObjectKind::View), (views[1], ObjectKind::View), (id, ObjectKind::Sketch)]
    );
    let (lo, hi, perimeter) = reach(cached_sketch_group(&before.scene, id));
    assert!(lo.dist(Vec2::new(15.0, 10.0)) < 1e-9 && hi.dist(Vec2::new(55.0, 30.0)) < 1e-9 && (perimeter - 120.0).abs() < 1e-9);
    let counts = (s.drawing_scenes.projections, s.drawing_scenes.sketch_solves);
    let sketch_bytes = serde_json::to_string(cached_sketch_group(&before.scene, id)).unwrap();
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(front),"set":{"place":{"at":[200,150]}}}));
    let moved = extract(&mut s, sheet).unwrap();
    assert!(moved.stale.is_empty() && moved.stale_sketches.is_empty());
    assert_eq!((s.drawing_scenes.projections, s.drawing_scenes.sketch_solves), counts);
    assert_eq!(serde_json::to_string(cached_sketch_group(&moved.scene, id)).unwrap(), sketch_bytes);
    assert_eq!(bytes(&moved.scene), bytes(&built(&s, sheet).scene));
    run(&mut s, "drawing.sketch.edit", json!({"sketch":ids::encode(id)}));
    run(&mut s, "sketch.finish", json!({}));
    let editing_ended = extract(&mut s, sheet).unwrap();
    assert!(editing_ended.stale_sketches.is_empty() && Arc::ptr_eq(&editing_ended.scene, &moved.scene));
    assert_eq!((s.drawing_scenes.projections, s.drawing_scenes.sketch_solves), counts);
}

/// A view's sketch is in model millimetres in the view's plane (#5425). On paper it is drawn through
/// its view: at the view's scale, with the view's line width, where the view puts that plane, over
/// the view's lines. Moving or rescaling the view takes the sketch with it, solving nothing again.
#[test]
fn a_views_sketch_is_drawn_through_its_view_and_goes_with_it_without_solving_again() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let made = run(&mut s, "drawing.sketch.create", json!({"owner":ids::encode(front)}));
    assert_eq!((made["sheet"].as_str(), made["view"].as_str()), (Some(&*ids::encode(sheet)), Some(&*ids::encode(front))));
    let id = ids::decode(made["sketch"].as_str().unwrap()).unwrap();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[50,0]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    // Where the view puts its plane's origin: its frame's map, then its centre, as its dimensions go.
    let placed = |s: &mut Session| {
        let shown = settled(s, sheet);
        assert_eq!(bytes(&shown.scene), bytes(&built(s, sheet).scene));
        let d = s.drawing("test").unwrap().clone();
        let centre = views_on(s, &d, sheet).unwrap().into_iter().find(|(view, ..)| *view == front).unwrap().2;
        let origin = s.drawing_scenes.views[&front].drawn.frame.unwrap().paper_map().apply(Vec2::ZERO) + centre;
        let (path, _, width) = stroke_path(&cached_sketch_group(&shown.scene, id).items[0]);
        let order: Vec<_> = shown.scene.groups.iter().map(|group| (group.object, group.kind)).collect();
        let at = |one| order.iter().position(|o| *o == one).unwrap();
        assert!(at((id, ObjectKind::Sketch)) > at((front, ObjectKind::View)), "over its view's lines");
        (path[0].start().dist(origin), path[0].length(), width)
    };
    let (off, length, width) = placed(&mut s);
    assert!(off < 1e-9 && (length - 25.0).abs() < 1e-9, "50 mm at 1:2 is 25 mm, from the plane's origin: {off} {length}");
    let line_group = s.drawing("test").unwrap().resolve_view(front).unwrap().line_group.value;
    assert_eq!(width, LineKind::Visible.width_mm(line_group), "a paper width, not scaled");
    let solves = s.drawing_scenes.sketch_solves;
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(front),"set":{"place":{"at":[200,160]}}}));
    let (off, length, _) = placed(&mut s);
    assert!(off < 1e-9 && (length - 25.0).abs() < 1e-9, "with its view: {off} {length}");
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(front),"set":{"scale":"1:1"}}));
    let (off, length, _) = placed(&mut s);
    assert!(off < 1e-9 && (length - 50.0).abs() < 1e-9, "at its new scale: {off} {length}");
    assert_eq!(s.drawing_scenes.sketch_solves, solves, "a move or a new scale solves nothing again");
}

/// A view turned on its sheet (#13044) turns its sketch with it, about the view's plane origin as its
/// lines turn, so the sketch keeps to the model it was drawn over: 50 mm along the plane's x at 1:2
/// runs 25 mm up the sheet at 90°, and at 30° along 30°. Turned back, the sketch is drawn as it was.
#[test]
fn a_turned_views_sketch_turns_with_it() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let made = run(&mut s, "drawing.sketch.create", json!({"owner":ids::encode(front)}));
    let id = ids::decode(made["sketch"].as_str().unwrap()).unwrap();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[50,0]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    let sketch_of = |s: &mut Session| serde_json::to_string(cached_sketch_group(&settled(s, sheet).scene, id)).unwrap();
    let unturned = sketch_of(&mut s);
    for degrees in [90.0_f64, 30.0] {
        run(&mut s, "drawing.view.edit", json!({"view":ids::encode(front),"set":{"rotation":degrees}}));
        let shown = settled(&mut s, sheet);
        assert_eq!(bytes(&shown.scene), bytes(&built(&s, sheet).scene));
        let d = s.drawing("test").unwrap().clone();
        let centre = views_on(&s, &d, sheet).unwrap().into_iter().find(|(view, ..)| *view == front).unwrap().2;
        let frame = s.drawing_scenes.views[&front].drawn.frame.unwrap();
        let resolved = d.resolve_view(front).unwrap();
        // The model point at the plane's (50, 0), on its unturned axes, where the turned view draws it.
        let at = |u: f64| frame.to_paper(resolved.basis.origin + resolved.basis.x * u) + centre;
        let (path, _, _) = stroke_path(&cached_sketch_group(&shown.scene, id).items[0]);
        let (start, end) = (path[0].start(), path[0].end());
        assert!(start.dist(at(0.0)) < 1e-9 && end.dist(at(50.0)) < 1e-9, "{degrees}: over the model: {start:?} {end:?}");
        let (sin, cos) = degrees.to_radians().det_sin_cos();
        assert!((end - start).dist(Vec2::new(cos, sin) * 25.0) < 1e-9, "{degrees}: {:?}", end - start);
    }
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(front),"set":{"rotation":0}}));
    assert_eq!(sketch_of(&mut s), unturned, "turned back, as it was");
}

/// A view's sketch whose view isn't drawn on the sheet says so; the sheet's own sketch still draws.
#[test]
fn a_views_sketch_whose_view_isnt_drawn_says_so_and_the_sheets_own_still_draws() {
    let (s, sheet, _) = front_and_top();
    let d = s.drawing("test").unwrap();
    let record = d.sheets.iter().find(|record| record.id == sheet).unwrap();
    let stroke = |id| Group {
        object: id,
        kind: ObjectKind::Sketch,
        items: vec![Item::Stroke {
            path: vec![Seg2::Line { a: Vec2::new(10.0, 10.0), b: Vec2::new(20.0, 10.0) }],
            closed: false,
            width_mm: 0.5,
            pattern: None,
        }],
    };
    let sketches = [
        DrawnSketch { group: Some(stroke(101)), status: SketchStatus::Drawn, view: Some(10) },
        DrawnSketch { group: Some(stroke(102)), status: SketchStatus::Drawn, view: None },
    ];
    let drawn = sketches.iter().enumerate().map(|(i, drawn)| (101 + i as u64, drawn));
    let (scene, _, _, states) = assemble_with_sketches(record, Projection::Third, &[], std::iter::empty::<(u64, Vec2, Drawn)>(), drawn).unwrap();
    assert!(matches!(&states[0].status, SketchStatus::Failed(why) if why.contains(NOT_DRAWN)), "{:?}", states[0].status);
    assert_eq!(states[1].status, SketchStatus::Drawn);
    assert_eq!(scene.groups.iter().filter(|group| group.kind == ObjectKind::Sketch).map(|group| group.object).collect::<Vec<_>>(), [102]);
}

/// A view's sketch reaches paper through its view's frame stroke by stroke: an item of another kind
/// (text, a fill, a picture) would stay in the plane's coordinates, so its sketch is refused and says
/// why. The view's other sketches still draw.
#[test]
fn a_views_sketch_holding_anything_but_strokes_is_refused_and_says_why() {
    let (s, sheet, [front, _]) = front_and_top();
    let d = s.drawing("test").unwrap();
    let record = d.sheets.iter().find(|record| record.id == sheet).unwrap();
    let frame = ViewFrame::new(cad_values::Plane::XY, "1:1".parse().unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap();
    let group = Some(Arc::new(Group { object: front, kind: ObjectKind::View, items: Vec::new() }));
    let view = Drawn {
        uncut_bodies: None,
        group,
        status: Status::Drawn,
        stats: None,
        boundary: None,
        plane_box: None,
        unbroken: None,
        frame: Some(frame),
        middle: Vec2::ZERO,
        owners: None,
        why: None,
        tessellation_failure: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        chord_mm: None,
        fonts: Vec::new(),
        holes: Holes::default(),
        cuts_nothing: false,
    };
    let stroke = Item::Stroke { path: vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::X }], closed: false, width_mm: 0.5, pattern: None };
    let style = solidcraft_sketch::TextStyle::default();
    let (runs, _) = solidcraft_sketch::paper_text("A", None, "", Vec2::ZERO, 3.5, 0.0, &style).unwrap().unwrap();
    let sketch = |id, items| DrawnSketch {
        group: Some(Group { object: id, kind: ObjectKind::Sketch, items }),
        status: SketchStatus::Drawn,
        view: Some(front),
    };
    let sketches = [sketch(101, vec![stroke.clone(), Item::Text(runs[0].clone())]), sketch(102, vec![stroke])];
    let drawn = sketches.iter().enumerate().map(|(i, drawn)| (101 + i as u64, drawn));
    let (scene, _, _, states) =
        assemble_with_sketches(record, Projection::Third, &[], std::iter::once((front, Vec2::new(100.0, 100.0), &view)), drawn).unwrap();
    assert!(matches!(&states[0].status, SketchStatus::Failed(why) if why.contains("not supported yet")), "{:?}", states[0].status);
    assert_eq!(states[1].status, SketchStatus::Drawn);
    assert_eq!(scene.groups.iter().filter(|group| group.kind == ObjectKind::Sketch).map(|group| group.object).collect::<Vec<_>>(), [102]);
}

#[test]
fn sheet_sketch_provider_reuses_sheets_and_retires_deleted_undone_and_closed_owners() {
    let (mut s, drawing, first) = stroke_editor();
    let first_sheet = s.drawing("test").unwrap().sheets[0].id;
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,10]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    let second_sheet = run(&mut s, "drawing.sheet.add", json!({"name":"Second"}));
    let second_sheet = ids::decode(second_sheet["sheet"].as_str().unwrap()).unwrap();
    let second = run(&mut s, "drawing.sketch.create", json!({"owner":ids::encode(second_sheet)}));
    let second = ids::decode(second["sketch"].as_str().unwrap()).unwrap();
    run(&mut s, "sketch.line", json!({"points":[[60,60],[90,60]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    let first_scene = settled(&mut s, first_sheet);
    let second_scene = settled(&mut s, second_sheet);
    assert_eq!(s.drawing_scenes.sketch_solves, 2);
    let again = extract(&mut s, first_sheet).unwrap();
    assert!(again.stale_sketches.is_empty());
    assert_eq!(bytes(&again.scene), bytes(&first_scene.scene));
    assert_eq!(s.drawing_scenes.sketch_solves, 2, "switching sheets retains settled drawing entries");
    assert!(again.scene.groups.iter().all(|group| group.kind != ObjectKind::Sketch || group.object == first));
    extract(&mut s, second_sheet).unwrap();
    run(&mut s, "drawing.sheet.delete", json!({"sheet":ids::encode(second_sheet),"contents":"delete"}));
    assert!(!step(&mut s), "a deleted extracted sheet supplies no work");
    assert!(extract(&mut s, second_sheet).is_err());
    let remaining = settled(&mut s, first_sheet);
    assert!(remaining.scene.groups.iter().all(|group| group.object != second));
    assert!(!s.drawing_scenes.sketches.contains_key(&second));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(extract(&mut s, second_sheet).unwrap().stale_sketches, [second]);
    assert_eq!(bytes(&settled(&mut s, second_sheet).scene), bytes(&second_scene.scene));
    run(&mut s, "drawing.close", json!({}));
    assert!(s.drawing_scenes.sketches.is_empty() && s.drawing_scenes.source.is_none() && s.drawing_scenes.context.is_none());
    assert!(!step(&mut s));
    run(&mut s, "drawing.open", json!({"drawing":ids::encode(drawing)}));
    assert_eq!(extract(&mut s, first_sheet).unwrap().stale_sketches, [first]);
    assert_eq!(bytes(&settled(&mut s, first_sheet).scene), bytes(&first_scene.scene));
    let document = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut reopened = Session::new(document);
    run(&mut reopened, "drawing.open", json!({"drawing":ids::encode(drawing)}));
    assert_eq!(bytes(&settled(&mut reopened, second_sheet).scene), bytes(&second_scene.scene));
}

#[test]
fn sheet_sketch_provider_caches_named_source_failures_and_recovers_without_global_error_blocking() {
    let (mut s, drawing, id) = stroke_editor();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    run(&mut s, "sketch.line", json!({"points":[["Inset + 5","10"],["Inset + 20","10"]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    s.doc_mut().params.iter_mut().find(|param| param.name == "Inset").unwrap().expr = "Missing + 1 mm".into();
    let doc = s.doc.clone();
    let model = s.model.state();
    let history = (s.evaluations, s.undo.len(), s.redo.len());
    let pending = extract(&mut s, sheet).unwrap();
    assert_eq!(pending.stale_sketches, [id]);
    assert!(pending.sketches.is_empty() && s.drawing_scenes.sketch_solves == 0);
    assert!(!step(&mut s));
    let failed = extract(&mut s, sheet).unwrap();
    assert!(failed.stale_sketches.is_empty());
    assert!(matches!(&failed.sketches[0].status, SketchStatus::Failed(why) if why.contains(&ids::encode(id)) && why.contains("Inset")));
    assert!(failed.scene.groups.iter().all(|group| group.kind != ObjectKind::Sketch));
    for _ in 0..3 {
        assert!(!step(&mut s));
        let cached = extract(&mut s, sheet).unwrap();
        assert!(Arc::ptr_eq(&cached.scene, &failed.scene) && cached.generation == failed.generation);
    }
    assert_eq!(s.drawing_scenes.sketch_solves, 1);
    assert!(Arc::ptr_eq(&doc, &s.doc) && Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!((s.evaluations, s.undo.len(), s.redo.len()), history);
    s.doc_mut().set_param("Inset", "1 in", Some("in"), None).unwrap();
    let restored = settled(&mut s, sheet);
    assert_eq!(restored.sketches[0].status, SketchStatus::Drawn);
    s.doc_mut().params.push(solidcraft_doc::Param {
        name: "Unrelated".into(),
        expr: "NoSuchParameter".into(),
        unit: "mm".into(),
        comment: String::new(),
        model: false,
    });
    assert!(s.doc.param_values().1.contains_key("Unrelated"));
    assert_eq!(settled(&mut s, sheet).sketches[0].status, SketchStatus::Drawn);
    let mut no_source = (**s.drawing("test").unwrap()).clone();
    let sources = std::mem::take(&mut no_source.sources);
    // A new drawing's sheet documents its design (#19009); with no source it documents nothing.
    for page in &mut no_source.sheets {
        Arc::make_mut(page).documents = None;
    }
    no_source.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(no_source));
    let failed = settled(&mut s, sheet);
    assert!(
        matches!(&failed.sketches[0].status, SketchStatus::Failed(why) if why.contains("declared design source") && why.contains(&ids::encode(id)))
    );
    let count = s.drawing_scenes.sketch_solves;
    assert!(!step(&mut s));
    assert_eq!(s.drawing_scenes.sketch_solves, count);
    let mut repaired = (**s.doc.drawing(drawing).unwrap()).clone();
    repaired.sources = sources;
    s.doc_mut().put_drawing(Arc::new(repaired));
    assert_eq!(settled(&mut s, sheet).sketches[0].status, SketchStatus::Drawn);
}

/// A sheet sketch whose parameter is gone (a file saved before #39397) still shows, at its saved
/// size, and opens for repair; the sheet counts it as failed until then, so no export leaves with
/// a stale size.
#[test]
fn a_sheet_sketch_with_a_missing_parameter_is_shown_and_repaired_but_not_exported() {
    let (mut s, _, id) = stroke_editor();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    run(&mut s, "sketch.line", json!({"points":[[10,10],[50,10]],"ids":["sized"],"infer":false}));
    run(&mut s, "sketch.dimension", json!({"entities":["sized"],"value":"2 * Inset"}));
    run(&mut s, "sketch.finish", json!({}));
    let drawn = |scene: &SheetView| scene.scene.groups.iter().filter(|group| group.kind == ObjectKind::Sketch).cloned().collect::<Vec<_>>();
    let before = drawn(&settled(&mut s, sheet));
    s.doc_mut().params.retain(|param| param.name != "Inset");
    let shown = settled(&mut s, sheet);
    assert!(matches!(&shown.sketches[0].status, SketchStatus::Failed(why) if why.contains("unknown source parameter `Inset`")));
    assert_eq!(drawn(&shown), before, "drawn as it was saved");
    let path = std::env::temp_dir().join("solidcraft-missing-parameter.pdf");
    let why = s.execute("drawing.export", &json!({"sheet":ids::encode(sheet),"format":"pdf","path":path})).unwrap_err().to_string();
    assert!(why.contains("Inset") && !path.exists(), "{why}");

    let opened = run(&mut s, "drawing.sketch.edit", json!({"sketch":ids::encode(id)}));
    assert_eq!(opened["missing_parameters"], json!(["Inset"]));
    let dimension = opened["constraints"].as_array().unwrap().last().unwrap().clone();
    run(&mut s, "sketch.delete", json!({"entities":[dimension]}));
    run(&mut s, "sketch.dimension", json!({"entities":["sized"],"value":"30 mm"}));
    let finished = run(&mut s, "sketch.finish", json!({}));
    assert_eq!(finished.get("missing_parameters"), None);
    assert_eq!(settled(&mut s, sheet).sketches[0].status, SketchStatus::Drawn);
}

#[test]
fn sheet_sketch_provider_invalid_header_failures_follow_repairs_with_the_same_sketch_arc() {
    let (mut s, _, id) = stroke_editor();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,10]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    let record = s.drawing("test").unwrap().sheet_sketch(id).unwrap().clone();
    let before = settled(&mut s, sheet);
    let mut invalid = (**s.drawing("test").unwrap()).clone();
    let name = std::mem::take(&mut invalid.name);
    s.doc_mut().put_drawing(Arc::new(invalid));
    let failed = settled(&mut s, sheet);
    assert!(matches!(&failed.sketches[0].status, SketchStatus::Failed(why) if why.contains(&ids::encode(id))));
    assert!(failed.scene.groups.iter().all(|group| group.kind != ObjectKind::Sketch));
    let count = s.drawing_scenes.sketch_solves;
    assert!(!step(&mut s));
    assert_eq!(s.drawing_scenes.sketch_solves, count);
    let mut repaired = (**s.drawing("test").unwrap()).clone();
    repaired.name = name;
    assert!(Arc::ptr_eq(repaired.sheet_sketch(id).unwrap(), &record));
    s.doc_mut().put_drawing(Arc::new(repaired));
    let after = settled(&mut s, sheet);
    assert_eq!(after.sketches[0].status, SketchStatus::Drawn);
    assert_eq!(bytes(&after.scene), bytes(&before.scene));
    assert_eq!(s.drawing_scenes.sketch_solves, count + 1);
}

#[test]
fn sheet_sketch_assembly_budget_names_only_the_excluded_sketch_and_can_recover() {
    let (s, sheet, _) = front_and_top();
    let d = s.drawing("test").unwrap();
    let record = d.sheets.iter().find(|record| record.id == sheet).unwrap();
    let group = |id, kind, n: usize| Group {
        object: id,
        kind,
        items: vec![Item::Stroke {
            path: (0..n).map(|i| Seg2::Line { a: Vec2::new(i as f64 * 1e-3, 0.0), b: Vec2::new((i + 1) as f64 * 1e-3, 0.0) }).collect(),
            closed: false,
            width_mm: 0.5,
            pattern: None,
        }],
    };
    // This assembly has no frame text (`assemble_with_sketches` gives it none): the border's lines alone.
    let lines = record.border.as_ref().unwrap().layout(&record.sheet).unwrap().paper(sheet);
    let left = MAX_RECORDS - lines.iter().map(Group::records).sum::<usize>();
    let view = Drawn {
        uncut_bodies: None,
        tessellation_failure: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        group: Some(Arc::new(group(10, ObjectKind::View, left - 12))),
        status: Status::Drawn,
        stats: None,
        boundary: None,
        plane_box: None,
        unbroken: None,
        frame: None,
        middle: Vec2::ZERO,
        owners: None,
        why: None,
        chord_mm: None,
        fonts: Vec::new(),
        holes: Holes::default(),
        cuts_nothing: false,
    };
    let sketches = [
        DrawnSketch { group: Some(group(101, ObjectKind::Sketch, 10)), status: SketchStatus::Drawn, view: None },
        DrawnSketch { group: Some(group(102, ObjectKind::Sketch, 8)), status: SketchStatus::Drawn, view: None },
    ];
    let drawn = || sketches.iter().enumerate().map(|(i, drawn)| (101 + i as u64, drawn));
    let (scene, views, _, states) =
        assemble_with_sketches(record, Projection::Third, &[], std::iter::once((10, Vec2::ZERO, &view)), drawn()).unwrap();
    assert_eq!(views[0].status, Status::Drawn);
    assert!(matches!(&states[0].status, SketchStatus::Failed(why) if why.contains(&ids::encode(101)) && why.contains(&MAX_RECORDS.to_string())));
    assert_eq!(states[1].status, SketchStatus::Drawn);
    assert_eq!(scene.groups.iter().map(Group::records).sum::<usize>(), MAX_RECORDS);
    assert_eq!(scene.groups.iter().skip(3).map(|group| group.object).collect::<Vec<_>>(), [10, 102]);
    let (_, _, _, recovered) = assemble_with_sketches(record, Projection::Third, &[], std::iter::empty::<(u64, Vec2, Drawn)>(), drawn()).unwrap();
    assert!(recovered.iter().all(|state| state.status == SketchStatus::Drawn), "composition budget failures are not permanent geometry failures");
}

#[test]
fn sheet_sketch_strokes_refuse_tiny_arcs_that_shared_pieces_widen() {
    use solidcraft_sketch::CurveKind;
    let (mut s, owner, id) = stroke_editor();
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,10]],"infer":false}));
    let mut solved = s.doc.solve_sheet_sketch(owner, id).unwrap();
    solved.sketch.curves[0].kind = CurveKind::Arc { c: 0, a: 1, b: 2 };
    for (a, b) in [(Vec2::new(1000.0, 0.0), Vec2::new(1000.0, 5e-10)), (Vec2::new(-1000.0, 2.5e-10), Vec2::new(-1000.0, -2.5e-10))] {
        solved.sketch.points[1].pos = a;
        solved.sketch.points[2].pos = b;
        let why = sketch::paper_group(&solved, 0.5).unwrap_err().to_string();
        assert!(why.contains("sweep") && why.contains(&solved.sketch.curves[0].id), "{why}");
        // The opposite travel is a real almost-full turn, which must remain printable.
        solved.sketch.points[1].pos = b;
        solved.sketch.points[2].pos = a;
        let group = sketch::paper_group(&solved, 0.5).unwrap();
        let (path, closed, _) = stroke_path(&group.items[0]);
        assert!(!closed);
        assert!(matches!(path,[Seg2::Arc{sweep,..}] if *sweep > std::f64::consts::TAU-1e-10 && *sweep <=std::f64::consts::TAU));
    }
    solved.sketch.points[1].pos = Vec2::new(1000.0, 0.0);
    solved.sketch.points[2].pos = solved.sketch.points[1].pos;
    let group = sketch::paper_group(&solved, 0.5).unwrap();
    let (path, closed, _) = stroke_path(&group.items[0]);
    assert!(closed && matches!(path,[Seg2::Arc{sweep,..}] if *sweep == std::f64::consts::TAU));
}

#[test]
fn sheet_sketch_strokes_name_an_arc_past_paper_tolerance_even_when_solved() {
    use solidcraft_sketch::CurveKind;
    let (mut s, owner, id) = stroke_editor();
    run(&mut s, "sketch.arc.center_point", json!({"center":[30,40],"start":[40,40],"sweep":90}));
    let mut drawing = (**s.doc.drawing(owner).unwrap()).clone();
    let record = Arc::make_mut(&mut drawing.sketches[0]);
    let CurveKind::Arc { b, .. } = record.sketch.curves[0].kind else { panic!("not an arc") };
    record.sketch.points[b].pos.y += 5e-8;
    for point in &mut record.sketch.points {
        point.fixed = true;
    }
    record.sketch.curves[0].fixed = true;
    drawing.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(drawing));
    let before = s.doc.clone();
    let solved = s.doc.solve_sheet_sketch(owner, id).unwrap();
    assert!(solved.report.keeps_orientation());
    assert!(solved.report.max_residual > solidcraft_geom::EPS && solved.report.max_residual < 1e-6, "{:?}", solved.report);
    assert_eq!(solved.sketch.points, before.drawing(owner).unwrap().sheet_sketch(id).unwrap().sketch.points);
    let why = sketch::paper_group(&solved, 0.5).unwrap_err().to_string();
    assert!(why.contains("paper endpoint tolerance") && why.contains(&solved.sketch.curves[0].id), "{why}");
    assert!(Arc::ptr_eq(&before, &s.doc));
}

/// One real sheet keeps upstream dimension frames/status and authored sketch millimetres together.
#[test]
fn dimensions_and_sheet_sketches_share_one_scene_and_one_work_item_per_tick() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let dimension = top_edge(&mut s, front);
    let made = run(&mut s, "drawing.sketch.create", json!({"owner": ids::encode(sheet)}));
    let sketch = ids::decode(made["sketch"].as_str().unwrap()).unwrap();
    run(&mut s, "sketch.line", json!({"points": [[15, 10], [55, 10]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let doc = s.doc.clone();
    let model = s.model.state();
    let history = (s.undo.len(), s.redo.len(), s.evaluations);
    let first = extract(&mut s, sheet).unwrap();
    assert_eq!(first.stale.len(), 2);
    assert_eq!(first.stale_sketches, vec![sketch]);
    let mut work = Vec::new();
    let provided = loop {
        assert!(work.len() < 4, "two view jobs including their annotations and one sketch suffice");
        let projections = s.drawing_scenes.projections;
        let solves = s.drawing_scenes.sketch_solves;
        let serial = s.drawing_scenes.dimensions.get(&dimension).map(|entry| entry.serial);
        let more = step(&mut s);
        let one = (
            s.drawing_scenes.projections - projections,
            s.drawing_scenes.sketch_solves - solves,
            usize::from(s.drawing_scenes.dimensions.get(&dimension).map(|entry| entry.serial) != serial),
        );
        // A current view job returns its own annotations with its projection.
        // It must never perform the separately scheduled sheet-sketch solve too.
        assert!(matches!(one, (1, 0, 0 | 1) | (0, 0, 1) | (0, 1, 0)), "one job per tick: {one:?}");
        work.push(one);
        let now = extract(&mut s, sheet).unwrap();
        if !more {
            assert!(now.stale.is_empty() && now.stale_dimensions.is_empty() && now.stale_sketches.is_empty());
            break now;
        }
    };
    assert_eq!(work.len(), 3);
    assert_eq!(work[2], (0, 1, 0));
    assert!(work[..2].contains(&(1, 0, 1)) && work[..2].contains(&(1, 0, 0)), "one view job carries the dimension: {work:?}");
    let expected = built(&s, sheet);
    assert_eq!(bytes(&provided.scene), bytes(&expected.scene));
    assert_eq!(provided.dimensions, expected.dimensions);
    assert_eq!(provided.dimensions[0].status, solidcraft_doc::drawing::dimension::Status::Ok);
    assert!(provided.dimensions[0].drawn);
    assert_eq!(provided.sketches[0].status, SketchStatus::Drawn);
    let kinds: Vec<_> = provided.scene.groups.iter().map(|group| group.kind).collect();
    let dimension_at = kinds.iter().position(|kind| *kind == ObjectKind::Dimension).unwrap();
    let sketch_at = kinds.iter().position(|kind| *kind == ObjectKind::Sketch).unwrap();
    assert!(kinds[..dimension_at].contains(&ObjectKind::View) && dimension_at < sketch_at);
    let tips: Vec<_> = group_of(&provided.scene, dimension)
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Fill { region } => Some(region.outer.segs[0].start()),
            _ => None,
        })
        .collect();
    assert_eq!(tips.len(), 2);
    assert!(((tips[0].x - tips[1].x).abs() - 50.0).abs() < 1e-9, "{tips:?}");
    assert!(tips.iter().all(|tip| (tip.y - 165.0).abs() < 1e-9), "{tips:?}");
    let (path, closed, _) = stroke_path(&cached_sketch_group(&provided.scene, sketch).items[0]);
    assert!(!closed);
    assert_eq!(path, &[Seg2::Line { a: Vec2::new(15.0, 10.0), b: Vec2::new(55.0, 10.0) }]);
    let exported = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert_eq!(exported["dimensions"], json!([{"dimension": ids::encode(dimension), "view": ids::encode(front), "status": "ok", "drawn": true}]));
    assert_eq!(exported["sketches"], json!([{"sketch": ids::encode(sketch), "status": "drawn"}]));
    let prepared = provided.scene.prepare().unwrap();
    let (svg, _) = solidcraft_io::paper::paper_svg(&prepared, &solidcraft_geom::paper::NoPictures, solidcraft_doc::drawing::DEFAULT_DPI).unwrap();
    assert_eq!(exported["svg"].as_str().unwrap().as_bytes(), svg);
    assert!(Arc::ptr_eq(&doc, &s.doc) && Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!((s.undo.len(), s.redo.len(), s.evaluations), history);

    let (projections, solves, serial) =
        (s.drawing_scenes.projections, s.drawing_scenes.sketch_solves, s.drawing_scenes.dimensions[&dimension].serial);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [170.0, 130.0]}}}));
    let moved_scene = settled(&mut s, sheet);
    assert_eq!((s.drawing_scenes.projections, s.drawing_scenes.sketch_solves), (projections, solves));
    assert_eq!(s.drawing_scenes.dimensions[&dimension].serial, serial, "a view move does not reread dimensions");
    assert_eq!(bytes_of(group_of(&moved_scene.scene, dimension)), bytes_of(&moved(group_of(&provided.scene, dimension), Vec2::new(20.0, -20.0))));
    assert_eq!(bytes_of(cached_sketch_group(&moved_scene.scene, sketch)), bytes_of(cached_sketch_group(&provided.scene, sketch)));

    run(&mut s, "drawing.dimension.edit", json!({"dimension": ids::encode(dimension), "set": {"offset_mm": 20.0}}));
    let stale = extract(&mut s, sheet).unwrap();
    assert!(stale.stale.is_empty());
    assert_eq!(stale.stale_dimensions, vec![dimension]);
    assert_eq!(stale.stale_sketches, vec![sketch], "the existing complete-Drawing sketch admission key remains conservative");
    assert!(step(&mut s), "the dimension batch leaves the independently stale sketch for another tick");
    assert_eq!((s.drawing_scenes.projections, s.drawing_scenes.sketch_solves), (projections, solves));
    let between = extract(&mut s, sheet).unwrap();
    assert!(between.stale_dimensions.is_empty());
    assert_eq!(between.stale_sketches, vec![sketch]);
    assert!(!step(&mut s));
    assert_eq!((s.drawing_scenes.projections, s.drawing_scenes.sketch_solves), (projections, solves + 1));
    let edited = extract(&mut s, sheet).unwrap();
    assert_eq!(bytes(&edited.scene), bytes(&built(&s, sheet).scene));
    assert_ne!(bytes_of(group_of(&edited.scene, dimension)), bytes_of(group_of(&moved_scene.scene, dimension)));
    assert_eq!(bytes_of(cached_sketch_group(&edited.scene, sketch)), bytes_of(cached_sketch_group(&provided.scene, sketch)));
}

/// Closed deferred drawings keep authored paper marks without retaining the source document.
#[test]
fn held_sheet_sketch_survives_close_reopen_and_scratch_export() {
    let (mut s, drawing, sketch) = stroke_editor();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,10]],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "drawing.set", json!({"updates":"deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let before = settled(&mut s, sheet);
    let marks = bytes_of(cached_sketch_group(&before.scene, sketch));
    run(&mut s, "drawing.close", json!({}));
    assert!(s.drawing_scenes.sketches.is_empty());
    assert!(s.drawing_scenes.source.is_none() && s.drawing_scenes.context.is_none());
    let kept = s.drawing_scenes.kept.of(drawing).unwrap();
    assert_eq!(bytes_of(kept.sketches[&sketch].drawn.group.as_ref().unwrap()), marks);
    run(&mut s, "drawing.open", json!({"drawing":ids::encode(drawing)}));
    let export = json!({"sheet":ids::encode(sheet),"format":"svg"});
    let there = s.scratch_as_shown().execute("drawing.export", &export).unwrap();
    let here = run(&mut s, "drawing.export", export);
    assert_eq!((&there["svg"], &there["out_of_date"]), (&here["svg"], &here["out_of_date"]));
    assert!(here["out_of_date"].as_array().unwrap().contains(&json!(ids::encode(sketch))), "{here}");
    let held = extract(&mut s, sheet).unwrap();
    assert_eq!(bytes_of(cached_sketch_group(&held.scene, sketch)), marks);
    assert_eq!(held.stale_sketches, [sketch]);
    assert!(!step(&mut s), "held means no sketch solve");
    run(&mut s, "drawing.update", json!({}));
    let updated = settled(&mut s, sheet);
    assert!(updated.stale_sketches.is_empty());
    assert_eq!(bytes_of(cached_sketch_group(&updated.scene, sketch)), marks);
}

fn w38d_scene_fixture() -> (Session, u64, u64, u64, Value) {
    let (mut s, drawing, sketch) = stroke_editor();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[15,10],"p1":[55,30]}));
    run(&mut s, "sketch.finish", json!({}));
    let inspected = run(&mut s, "drawing.fill.profiles", json!({"sketch":ids::encode(sketch)}));
    let boundary = inspected["fill_profiles"]["boundaries"][0].clone();
    (s, drawing, sheet, sketch, boundary)
}

fn w38d_create_fill(s: &mut Session, sketch: u64, boundary: &Value, paint: Value) -> u64 {
    let reply = run(s, "drawing.sketch.fill", json!({"sketch":ids::encode(sketch),"boundary":boundary,"paint":paint}));
    ids::decode(reply["fills"][0]["fill"].as_str().unwrap()).unwrap()
}

#[test]
fn sheet_fill_provider_extract_does_no_work_and_multiple_fills_share_one_region_solve() {
    let (mut s, drawing, sheet, sketch, boundary) = w38d_scene_fixture();
    let a = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"solid"}));
    let b = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"solid"}));
    let mut expected = [a, b];
    expected.sort_unstable();
    let doc = s.doc.clone();
    let model = s.model.state();
    let counters = (s.evaluations, s.undo.len(), s.redo.len(), s.revision);
    let initial = extract(&mut s, sheet).unwrap();
    assert_eq!(initial.stale_fills, expected);
    assert!(initial.fills.is_empty());
    assert_eq!((s.drawing_scenes.fill_solves, s.drawing_scenes.fill_expansions), (0, 0));
    assert!(step(&mut s));
    let partial = extract(&mut s, sheet).unwrap();
    assert_eq!(partial.fills.len(), 1);
    assert_eq!(partial.stale_fills.len(), 1);
    assert_eq!((s.drawing_scenes.fill_solves, s.drawing_scenes.fill_expansions), (1, 1));
    let complete = settled(&mut s, sheet);
    assert!(complete.stale_fills.is_empty() && complete.stale_sketches.is_empty());
    assert_eq!(
        complete.fills.iter().map(|fill| (fill.fill, fill.sketch, fill.status.name())).collect::<Vec<_>>(),
        expected.map(|id| (id, sketch, "drawn"))
    );
    assert_eq!((s.drawing_scenes.fill_solves, s.drawing_scenes.fill_expansions, s.drawing_scenes.sketch_solves), (1, 2, 1));
    assert_eq!(bytes(&complete.scene), bytes(&build(&s, s.doc.drawing(drawing).unwrap(), sheet).unwrap().scene));
    assert!(Arc::ptr_eq(&doc, &s.doc) && Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!((s.evaluations, s.undo.len(), s.redo.len(), s.revision), counters);
    let again = extract(&mut s, sheet).unwrap();
    assert!(Arc::ptr_eq(&complete.scene, &again.scene));
    assert!(!step(&mut s));
}

#[test]
fn sheet_fill_provider_delete_undo_sheet_switch_and_reopen_forget_the_right_entries() {
    let (mut s, drawing, sheet, sketch, boundary) = w38d_scene_fixture();
    let fill = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"solid"}));
    let other = run(&mut s, "drawing.sheet.add", json!({"name":"Other"}))["sheet"].as_str().and_then(ids::decode).unwrap();
    let before = settled(&mut s, sheet);
    let count = s.drawing_scenes.fill_solves;
    let blank = settled(&mut s, other);
    assert!(blank.fills.is_empty() && blank.stale_fills.is_empty());
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
    assert_eq!(s.drawing_scenes.fill_solves, count, "switching sheets does not change a source dependency");
    run(&mut s, "drawing.fill.delete", json!({"fill":ids::encode(fill)}));
    let deleted = extract(&mut s, sheet).unwrap();
    assert!(deleted.fills.is_empty() && deleted.scene.groups.iter().all(|group| group.kind != ObjectKind::Fill));
    assert!(!s.drawing_scenes.fills.contains_key(&fill) && !s.drawing_scenes.fill_regions.contains_key(&sketch));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(extract(&mut s, sheet).unwrap().stale_fills, [fill]);
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
    run(&mut s, "drawing.close", json!({}));
    assert!(s.drawing_scenes.fills.is_empty() && s.drawing_scenes.fill_regions.is_empty());
    run(&mut s, "drawing.open", json!({"drawing":ids::encode(drawing)}));
    assert_eq!(extract(&mut s, sheet).unwrap().stale_fills, [fill]);
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
    run(&mut s, "drawing.sheet.delete", json!({"sheet":ids::encode(sheet),"contents":"delete"}));
    assert!(!step(&mut s));
    assert!(extract(&mut s, sheet).is_err());
    assert!(settled(&mut s, other).fills.is_empty());
    assert!(s.drawing_scenes.fills.is_empty() && s.drawing_scenes.fill_regions.is_empty());
}

#[test]
fn sheet_fill_paints_between_views_and_sketches_in_physical_paper_coordinates() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let drawing = s.open_drawing.unwrap();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "document.units", json!({"units":"in"}));
    run(&mut s, "drawing.open", json!({"drawing":ids::encode(drawing)}));
    run(&mut s, "drawing.set", json!({"units":"in"}));
    let created = run(&mut s, "drawing.sketch.create", json!({"owner":ids::encode(sheet)}));
    let sketch = ids::decode(created["sketch"].as_str().unwrap()).unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[15,10],"p1":[55,30]}));
    run(&mut s, "sketch.finish", json!({}));
    let boundary = run(&mut s, "drawing.fill.profiles", json!({"sketch":ids::encode(sketch)}))["fill_profiles"]["boundaries"][0].clone();
    let fill = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"solid"}));
    let before = settled(&mut s, sheet);
    let kinds: Vec<_> = before.scene.groups.iter().map(|group| group.kind).collect();
    assert_eq!(&kinds[kinds.len() - 4..], &[ObjectKind::View, ObjectKind::View, ObjectKind::Fill, ObjectKind::Sketch]);
    let paint = before.scene.groups.iter().find(|group| group.object == fill && group.kind == ObjectKind::Fill).unwrap();
    let Item::Fill { region } = &paint.items[0] else { panic!("solid region disappeared") };
    assert!((region.area() - 800.0).abs() < 1e-7);
    assert!(region.outer.segs.iter().any(|seg| seg.start().dist(Vec2::new(15.0, 10.0)) < 1e-9));
    let projections = s.drawing_scenes.projections;
    let solves = s.drawing_scenes.fill_solves;
    let data = serde_json::to_string(paint).unwrap();
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(front),"set":{"place":{"at":[200,150]}}}));
    let moved = extract(&mut s, sheet).unwrap();
    assert!(moved.stale_fills.is_empty());
    assert_eq!((s.drawing_scenes.projections, s.drawing_scenes.fill_solves), (projections, solves));
    assert_eq!(
        serde_json::to_string(moved.scene.groups.iter().find(|group| group.object == fill && group.kind == ObjectKind::Fill).unwrap()).unwrap(),
        data
    );
    assert!(!step(&mut s));
}

#[test]
fn sheet_fill_provider_failed_source_is_cached_and_draws_no_retained_fill() {
    let (mut s, drawing, sheet, sketch, _) = w38d_scene_fixture();
    // Setters refuse unknown expressions. Start from a real, valid global
    // source, then remove it only after the initial fill has been certified.
    s.doc_mut().set_param("MissingFillSource", "Inset", Some("mm"), None).unwrap();
    let mut owner = (**s.doc.drawing(drawing).unwrap()).clone();
    for point in Arc::make_mut(&mut owner.sketches[0]).sketch.points.iter_mut().skip(1) {
        point.exprs = Some(Box::new(solidcraft_sketch::PointExprs { x: Some(format!("MissingFillSource + {} mm", point.pos.x - 25.4)), y: None }));
    }
    s.doc_mut().put_drawing(Arc::new(owner));
    let boundary = run(&mut s, "drawing.fill.profiles", json!({"sketch":ids::encode(sketch)}))["fill_profiles"]["boundaries"][0].clone();
    let fill = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"solid"}));
    let before = settled(&mut s, sheet);
    assert_eq!(before.fills.len(), 1);
    assert_eq!(before.fills[0].status, FillStatus::Drawn);
    assert!(before.scene.groups.iter().any(|group| group.kind == ObjectKind::Fill && group.object == fill));
    let retained = s.doc.drawing(drawing).unwrap().fills[0].last_region.clone();
    assert!(!s.doc.param_users("MissingFillSource").is_empty(), "a sheet sketch uses the parameters it names");
    assert!(s.doc_mut().remove_param("MissingFillSource").is_err());
    s.doc_mut().params.retain(|p| p.name != "MissingFillSource");
    assert!(s.doc.param("MissingFillSource").is_none());
    let doc = s.doc.clone();
    let evaluations = s.evaluations;
    let failed = settled(&mut s, sheet);
    assert!(matches!(&failed.fills[0].status, FillStatus::Failed(why) if why.contains("MissingFillSource") && why.contains(&ids::encode(fill))));
    assert!(failed.scene.groups.iter().all(|group| group.kind != ObjectKind::Fill));
    assert_eq!(s.doc.drawing(drawing).unwrap().fills[0].last_region, retained);
    let solves = s.drawing_scenes.fill_solves;
    assert!(!step(&mut s));
    assert_eq!(s.drawing_scenes.fill_solves, solves);
    assert!(Arc::ptr_eq(&doc, &s.doc) && s.evaluations == evaluations);
    s.doc_mut().set_param("MissingFillSource", "2 in", Some("in"), None).unwrap();
    let repaired = settled(&mut s, sheet);
    assert_eq!(repaired.fills[0].status, FillStatus::Drawn);
    assert_eq!(s.drawing_scenes.fill_solves, solves + 1);
    assert_eq!(s.evaluations, evaluations);
}

#[test]
fn sheet_fill_named_feature_source_change_updates_retention_without_drawing_history() {
    let (mut s, drawing, sheet, sketch, _) = w38d_scene_fixture();
    let feature = s.doc.features.iter().find(|feature| !feature.param_names.is_empty()).unwrap();
    let name = feature.param_names[0].clone();
    let mut owner = (**s.doc.drawing(drawing).unwrap()).clone();
    for point in Arc::make_mut(&mut owner.sketches[0]).sketch.points.iter_mut().skip(1) {
        point.exprs = Some(Box::new(solidcraft_sketch::PointExprs { x: Some(format!("{name} + {} mm", point.pos.x - 40.0)), y: None }));
    }
    s.doc_mut().put_drawing(Arc::new(owner));
    let boundary = run(&mut s, "drawing.fill.profiles", json!({"sketch":ids::encode(sketch)}))["fill_profiles"]["boundaries"][0].clone();
    let fill = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"solid"}));
    let before = s.doc.drawing(drawing).unwrap().fills[0].last_region.clone();
    assert!(before.outer.segs.iter().any(|seg| seg.start().dist(Vec2::new(15.0, 10.0)) < 1e-7));
    let user_params = s.doc.params.clone();
    let drawing_steps = s.undo.iter().filter(|step| step.part == Some(drawing)).count();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name":name,"expression":"60 mm"}));
    assert_eq!(s.doc.params, user_params, "named feature inputs are outside user parameter storage");
    assert_eq!(s.undo.iter().filter(|step| step.part == Some(drawing)).count(), drawing_steps);
    let newest = s.doc.drawing(drawing).unwrap().sheet_fill(fill).unwrap().last_region.clone();
    assert!(newest.outer.segs.iter().any(|seg| seg.start().dist(Vec2::new(35.0, 10.0)) < 1e-7));
    run(&mut s, "drawing.open", json!({"drawing":ids::encode(drawing)}));
    run(&mut s, "drawing.sketch.edit", json!({"sketch":ids::encode(sketch)}));
    run(&mut s, "sketch.delete", json!({"entities":[boundary["outer"][0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let lost = settled(&mut s, sheet);
    assert!(matches!(&lost.fills[0].status, FillStatus::LostBoundary(_)));
    assert_eq!(s.doc.drawing(drawing).unwrap().sheet_fill(fill).unwrap().last_region, newest);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut reopened, "drawing.open", json!({"drawing":ids::encode(drawing)}));
    let restored = settled(&mut reopened, sheet);
    assert!(matches!(&restored.fills[0].status, FillStatus::LostBoundary(_)));
    assert_eq!(bytes(&restored.scene), bytes(&lost.scene));
}

#[test]
fn sheet_fill_dots_are_physical_disks_and_unrepresentable_widths_refuse() {
    use solidcraft_doc::drawing::FillPaint;
    let (mut s, drawing, _, sketch, boundary) = w38d_scene_fixture();
    let imported = run(&mut s, "drawing.pattern.import", json!({"kind":"pat","source":"*DOTS,Original dots\n0,0,0,0,5,0,-5\n\n"}));
    let pattern = ids::decode(imported["patterns"][0]["id"].as_str().unwrap()).unwrap();
    let fill_id = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"hatch","pattern":ids::encode(pattern),"pen_width_mm":0.25}));
    let owner = s.doc.drawing(drawing).unwrap();
    let resolved = owner.resolve_sheet_fill(&s.doc, fill_id).unwrap();
    let group = fill::paper_group(owner, &resolved).unwrap();
    assert_eq!(group.kind.layer(), "FILL");
    assert_eq!(group.items.len(), 21, "seven strict-interior dots on each of y=15,20,25");
    let mut centers = Vec::new();
    for item in &group.items {
        let Item::Fill { region } = item else { panic!("a dot became a stroke") };
        assert!(region.holes.is_empty());
        assert!((region.area() - std::f64::consts::PI * 0.125f64.det_powi(2)).abs() < 1e-10);
        let Seg2::Arc { center, radius, .. } = region.outer.segs[0] else { panic!("a disk was sampled") };
        assert_eq!(radius, 0.125);
        centers.push((center.x as i32, center.y as i32));
    }
    centers.sort_unstable();
    let expected: Vec<_> = (4..=10).flat_map(|x| (3..=5).map(move |y| (x * 5, y * 5))).collect();
    assert_eq!(centers, expected);
    let scene = Scene::new(Vec2::new(80.0, 50.0), vec![group]);
    let prepared = scene.prepare().unwrap();
    let svg = solidcraft_io::paper::paper_svg(&prepared, &NoPictures, 300.0).unwrap().0;
    assert_eq!(String::from_utf8(svg).unwrap().matches("fill-rule=\"evenodd\"").count(), 21);
    let mut png = Vec::new();
    let report = solidcraft_io::paper::paper_png(
        &prepared,
        solidcraft_io::paper::PngOptions { dpi: 254.0, colour: solidcraft_io::paper::PngColour::Grey },
        &NoPictures,
        &mut png,
    )
    .unwrap();
    assert_eq!(report.pixels, [800, 500]);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    for width in [f64::from_bits(1), 1e-11, 1e-6, 1e-4] {
        let mut candidate = (**owner).clone();
        Arc::make_mut(candidate.fills.iter_mut().find(|fill| fill.id == fill_id).unwrap()).paint = FillPaint::Hatch { pattern, pen_width_mm: width };
        let selected = candidate.resolve_sheet_fill(&s.doc, fill_id).unwrap();
        let why = fill::paper_group(&candidate, &selected).unwrap_err().to_string();
        assert!(why.contains("dot") && why.contains(&ids::encode(fill_id)), "{width}: {why}");
    }
    let mut candidate = (**owner).clone();
    Arc::make_mut(candidate.fills.iter_mut().find(|fill| fill.id == fill_id).unwrap()).paint = FillPaint::Hatch { pattern, pen_width_mm: 1e-11 };
    let mut selected = candidate.resolve_sheet_fill(&s.doc, fill_id).unwrap();
    for seg in &mut selected.region.outer.segs {
        *seg = seg.mapped(|p| p + Vec2::new(99900.0, 99900.0), solidcraft_geom::ArcMap::turn(0.0, false));
    }
    let why = fill::paper_group(&candidate, &selected).unwrap_err().to_string();
    assert!(why.contains("filled disk at the dot centre"), "{why}");
}

/// A hatch dot is held to every grid a paper writer draws on, as io lists them, finest first: a dot
/// of 5 steps' radius on a grid (its quarter turns' chords merge there) is refused naming that grid.
#[test]
fn sheet_fill_dots_are_checked_on_every_paper_writers_grid() {
    use solidcraft_doc::drawing::FillPaint;
    let (mut s, drawing, _, sketch, boundary) = w38d_scene_fixture();
    let imported = run(&mut s, "drawing.pattern.import", json!({"kind":"pat","source":"*DOTS,Original dots\n0,0,0,0,5,0,-5\n\n"}));
    let pattern = ids::decode(imported["patterns"][0]["id"].as_str().unwrap()).unwrap();
    let fill_id = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"hatch","pattern":ids::encode(pattern),"pen_width_mm":0.25}));
    let owner = s.doc.drawing(drawing).unwrap();
    let grids = solidcraft_io::paper::writer_grids().unwrap();
    assert!(grids.windows(2).all(|w| w[0].per_mm() > w[1].per_mm()), "finest first");
    for grid in grids {
        let mut candidate = (**owner).clone();
        let pen_width_mm = 10.0 / grid.per_mm();
        Arc::make_mut(candidate.fills.iter_mut().find(|fill| fill.id == fill_id).unwrap()).paint = FillPaint::Hatch { pattern, pen_width_mm };
        let selected = candidate.resolve_sheet_fill(&s.doc, fill_id).unwrap();
        let why = fill::paper_group(&candidate, &selected).unwrap_err().to_string();
        assert!(why.contains(&format!("the {} steps/mm grid", grid.per_mm())), "{pen_width_mm}: {why}");
    }
}

#[test]
fn sheet_fill_solid_regions_keep_conic_and_quartic_bezier_geometry_exact() {
    use solidcraft_sketch::{CurveKind, Sketch};
    for conic in [true, false] {
        let (mut s, drawing, sheet, sketch, _) = w38d_scene_fixture();
        let mut owner = (**s.doc.drawing(drawing).unwrap()).clone();
        let mut geometry = Sketch::new();
        let controls = if conic {
            vec![[10.0, 10.0], [20.0, 30.0], [30.0, 10.0]]
        } else {
            vec![[10.0, 10.0], [10.0, 30.0], [20.0, 40.0], [30.0, 30.0], [30.0, 10.0]]
        };
        let points: Vec<_> = controls.iter().map(|p| geometry.add_point(Vec2::new(p[0], p[1]), None).unwrap()).collect();
        let first = points[0];
        let last = *points.last().unwrap();
        let kind = if conic {
            CurveKind::Conic { a: first, b: last, apex: points[1], rho: 0.4 }
        } else {
            CurveKind::Spline { pts: points, degree: 4, control: true, periodic: false, nurbs: None, handles: Vec::new() }
        };
        geometry.add_curve(kind, Some("cap")).unwrap();
        geometry.add_line_pts(last, first, Some("closing")).unwrap();
        for point in &mut geometry.points {
            point.fixed = true;
        }
        for curve in &mut geometry.curves {
            curve.fixed = true;
        }
        Arc::make_mut(&mut owner.sketches[0]).sketch = geometry;
        s.doc_mut().put_drawing(Arc::new(owner));
        let profiles = s.doc.drawing(drawing).unwrap().sheet_fill_profiles(&s.doc, sketch).unwrap();
        assert_eq!(profiles.uncertified, 0);
        assert_eq!(profiles.profiles.len(), 1);
        let boundary = serde_json::to_value(&profiles.profiles[0].boundary).unwrap();
        let id = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"solid"}));
        let scene = settled(&mut s, sheet);
        assert_eq!(scene.fills[0].status, FillStatus::Drawn);
        let group = scene.scene.groups.iter().find(|group| group.object == id && group.kind == ObjectKind::Fill).unwrap();
        let Item::Fill { region } = &group.items[0] else { panic!("solid fill lost its exact region") };
        let curve = region
            .outer
            .segs
            .iter()
            .find(|seg| if conic { matches!(seg, Seg2::Conic { .. }) } else { matches!(seg, Seg2::Bezier { n: 4, .. }) })
            .unwrap();
        let expected = Vec2::new(20.0, if conic { 18.0 } else { 31.25 });
        assert!(curve.point_at(0.5).dist(expected) < 1e-8, "analytic midpoint: {:?}", curve.point_at(0.5));
        // Current A3b admits this exact conic/quartic fill. Inspect its own SVG
        // group, so a surviving border or sketch stroke cannot mask a dropped fill.
        let prepared = scene.scene.prepare().unwrap();
        let written = solidcraft_io::paper::paper_svg(&prepared, &NoPictures, 300.0).unwrap().0;
        assert_eq!(solidcraft_io::paper::paper_svg(&prepared, &NoPictures, 300.0).unwrap().0, written, "deterministic actual fill export");
        let svg = std::str::from_utf8(&written).unwrap();
        let tag = format!("<g data-object=\"{id}\" data-kind=\"fill\">");
        assert_eq!(svg.matches(tag.as_str()).count(), 1, "the authored fill has its own layer-kind group");
        let painted = svg.split_once(tag.as_str()).unwrap().1.split_once("</g>").unwrap().0;
        assert_eq!(painted.matches("<path ").count(), 1, "one actual filled contour");
        assert!(painted.contains("<path fill=\"#000\" stroke=\"none\" fill-rule=\"evenodd\" d=\""), "opaque black even-odd fill: {painted}");
        assert!(!svg.contains("opacity=") && !painted.contains("<image"), "the fixture is painted at default full opacity");
        let data = painted.split_once(" d=\"").unwrap().1.split_once('"').unwrap().0;
        assert_eq!(data.matches('M').count(), 1);
        assert_eq!(data.matches('Z').count(), 1);
        assert!(data.ends_with('Z'), "the fill remains closed");
        let commands: Vec<_> = data.char_indices().filter(|(_, op)| op.is_ascii_alphabetic()).collect();
        let baseline = scene.scene.size_mm.y - 10.0;
        let (left, right) = (Vec2::new(10.0, baseline), Vec2::new(30.0, baseline));
        let (mut current, mut first_curve, mut last_curve) = (None, None, None);
        let (mut curves, mut lines, mut visible_curve) = (0usize, 0usize, false);
        for (at, &(start, op)) in commands.iter().enumerate() {
            let end = commands.get(at + 1).map_or(data.len(), |(next, _)| *next);
            let points: Vec<f64> = data[start + 1..end].split_whitespace().map(|number| number.parse().unwrap()).collect();
            assert!(points.iter().all(|number| number.is_finite()));
            match op {
                'M' => {
                    assert_eq!(points.len(), 2);
                    current = Some(Vec2::new(points[0], points[1]));
                }
                'C' => {
                    assert_eq!(points.len(), 6);
                    if first_curve.is_none() {
                        first_curve = Some(current.unwrap());
                    }
                    let end = Vec2::new(points[4], points[5]);
                    last_curve = Some(end);
                    current = Some(end);
                    visible_curve |= points[1] < baseline - 1.0 || points[3] < baseline - 1.0;
                    curves += 1;
                }
                'L' => {
                    assert_eq!(points.len(), 2);
                    let end = Vec2::new(points[0], points[1]);
                    let start = current.unwrap();
                    assert!((start == left && end == right) || (start == right && end == left));
                    current = Some(end);
                    lines += 1;
                }
                'Z' => assert!(points.is_empty()),
                _ => panic!("unexpected command in the actual conic/quartic filled path: {op}"),
            }
        }
        let (a, b) = (first_curve.unwrap(), last_curve.unwrap());
        assert!((a == left && b == right) || (a == right && b == left), "the actual curve retains both authored endpoints");
        assert!(curves > 0 && lines <= 1 && visible_curve, "the curved cap is visible; Z may supply its one closing line");
        let grid = prepared.on_grid(solidcraft_geom::paper::Grid::NANOMETRE).unwrap();
        let target = grid.groups.iter().find(|group| group.object == id && group.kind == ObjectKind::Fill).unwrap();
        let solidcraft_geom::paper::GridItem::Fill { loops } = &target.items[0] else { panic!("filled grid contour") };
        assert_eq!(loops.len(), 1);
        let cubics = loops[0].pieces.iter().filter(|piece| matches!(piece, solidcraft_geom::paper::Piece::Cubic { .. })).count();
        assert_eq!(curves, cubics, "every admitted curve piece is emitted in the fill's own path");
        let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(&reopened.drawing(drawing).unwrap().sheet_fill(id).unwrap().last_region, region);
    }
}

#[test]
fn held_sheet_fills_survive_close_reopen_and_scratch_export() {
    let (mut s, drawing, sheet, sketch, boundary) = w38d_scene_fixture();
    let fill = w38d_create_fill(&mut s, sketch, &boundary, json!({"kind":"solid"}));
    run(&mut s, "drawing.set", json!({"updates":"deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let before = settled(&mut s, sheet);
    let paint = bytes_of(group_of(&before.scene, fill));
    run(&mut s, "drawing.close", json!({}));
    assert!(s.drawing_scenes.fills.is_empty() && s.drawing_scenes.fill_regions.is_empty());
    let kept = s.drawing_scenes.kept.of(drawing).unwrap();
    assert_eq!(bytes_of(kept.fills[&fill].drawn.group.as_ref().unwrap()), paint);
    run(&mut s, "drawing.open", json!({"drawing":ids::encode(drawing)}));
    let export = json!({"sheet":ids::encode(sheet),"format":"svg"});
    let there = s.scratch_as_shown().execute("drawing.export", &export).unwrap();
    let here = run(&mut s, "drawing.export", export);
    assert_eq!((&there["svg"], &there["out_of_date"]), (&here["svg"], &here["out_of_date"]));
    assert!(here["out_of_date"].as_array().unwrap().contains(&json!(ids::encode(fill))), "{here}");
    let held = extract(&mut s, sheet).unwrap();
    assert_eq!(bytes_of(group_of(&held.scene, fill)), paint);
    assert_eq!(held.stale_fills, [fill]);
    assert!(!step(&mut s));
    run(&mut s, "drawing.update", json!({}));
    let current = settled(&mut s, sheet);
    assert!(current.stale_fills.is_empty());
    assert_eq!(bytes_of(group_of(&current.scene, fill)), paint);
}

#[test]
fn sheet_spline_retains_nonuniform_weighted_spans() {
    use solidcraft_sketch::{CurveKind, Nurbs, Sketch};
    let (s, owner, id) = stroke_editor();
    let mut solved = s.doc.solve_sheet_sketch(owner, id).unwrap();
    let mut geometry = Sketch::new();
    let pts = [(10.0, 10.0), (20.0, 30.0), (30.0, 20.0), (40.0, 30.0), (50.0, 10.0)]
        .into_iter()
        .map(|(x, y)| geometry.add_point(Vec2::new(x, y), None).unwrap())
        .collect();
    geometry
        .add_curve(
            CurveKind::Spline {
                pts,
                control: true,
                degree: 2,
                periodic: false,
                handles: Vec::new(),
                nurbs: Some(Nurbs { knots: vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0], weights: vec![1.0, 1.0, 0.5, 1.0, 1.0] }),
            },
            None,
        )
        .unwrap();
    solved.sketch = geometry;
    let group = sketch::paper_group(&solved, 0.5).unwrap();
    let Item::Stroke { path, .. } = &group.items[0] else { panic!("expected spline stroke") };
    assert_eq!(path.len(), 2, "repeated interior knots create two exact spans, not three");
    assert!(path[0].start().dist(Vec2::new(10.0, 10.0)) < 1e-9);
    assert!(path[0].end().dist(path[1].start()) < 1e-9);
    assert!(path[1].end().dist(Vec2::new(50.0, 10.0)) < 1e-9);
}

#[test]
fn sheet_spline_handles_are_retained_and_bounded() {
    use solidcraft_sketch::{CurveKind, Sketch};
    let (s, owner, id) = stroke_editor();
    let mut solved = s.doc.solve_sheet_sketch(owner, id).unwrap();
    let mut geometry = Sketch::new();
    let pts = [(10.0, 10.0), (20.0, 20.0), (30.0, 10.0)].into_iter().map(|(x, y)| geometry.add_point(Vec2::new(x, y), None).unwrap()).collect();
    let handles = [(12.0, 10.0), (22.0, 20.0), (32.0, 10.0)].into_iter().map(|(x, y)| geometry.add_point(Vec2::new(x, y), None).unwrap()).collect();
    geometry.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles }, None).unwrap();
    solved.sketch = geometry;
    let group = sketch::paper_group(&solved, 0.5).unwrap();
    let Item::Stroke { path, .. } = &group.items[0] else { panic!("expected spline stroke") };
    assert_eq!(path.len(), 2);
    let Seg2::Cubic { p0, p1, .. } = path[0] else { panic!("expected cubic") };
    assert!(p1.x > p0.x && (p1.y - p0.y).abs() < 1e-9, "authored horizontal tangent retained");
    if let CurveKind::Spline { handles, .. } = &mut solved.sketch.curves[0].kind {
        *handles = vec![usize::MAX; 501];
    }
    assert!(sketch::paper_group(&solved, 0.5).unwrap_err().to_string().contains("tangent handles"));
}

#[test]
fn sheet_centerline_survives_reopen_undo_redo_and_export() {
    let (mut s, owner, id) = stroke_editor();
    let line = run(&mut s, "sketch.line", json!({"points":[[50,50],[150,50]],"infer":false}))["curves"][0].clone();
    let strokes = |s: &Session| sketch::paper_group(&s.doc.solve_sheet_sketch(owner, id).unwrap(), 0.5).unwrap();
    let original = strokes(&s);
    let history = (s.undo.len(), s.evaluations);
    run(&mut s, "sketch.centerline", json!({"curves":[line],"value":true}));
    assert_eq!((s.undo.len(), s.evaluations), (history.0 + 1, history.1));
    let centerline = strokes(&s);
    assert!(matches!(centerline.items.as_slice(), [Item::Stroke { pattern: Some(_), .. }]));
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(sketch::paper_group(&reopened.solve_sheet_sketch(owner, id).unwrap(), 0.5).unwrap(), centerline);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(strokes(&s), original);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(strokes(&s), centerline);
    run(&mut s, "sketch.centerline", json!({"curves":[line]}));
    assert_eq!(strokes(&s), original);
    run(&mut s, "sketch.centerline", json!({"curves":[line],"value":true}));
    run(&mut s, "sketch.finish", json!({}));
    let sheet = s.doc.solve_sheet_sketch(owner, id).unwrap().sheet;
    run(&mut s, "drawing.sheet.set", json!({"sheet":ids::encode(sheet),"line_group":"0.7"}));
    let shown = settled(&mut s, sheet);
    assert_eq!(bytes(&shown.scene), bytes(&built(&s, sheet).scene));
    let group = cached_sketch_group(&shown.scene, id);
    let [Item::Stroke { width_mm, pattern: Some(dashes), .. }] = group.items.as_slice() else { panic!("{group:?}") };
    assert_eq!(*width_mm, 0.35);
    assert_eq!(dashes.lengths_mm, [24.0 * 0.35, 3.0 * 0.35, 0.5 * 0.35, 3.0 * 0.35]);
    let export = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    let svg = export["svg"].as_str().unwrap();
    let sketch = svg.split_once("data-kind=\"sketch\"").unwrap().1.split_once("</g>").unwrap().0;
    assert!(sketch.contains("stroke-dasharray="), "{sketch}");
}

#[test]
fn sheet_centerline_in_a_scaled_view_centers_the_pattern_in_paper_mm() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let made = run(&mut s, "drawing.sketch.create", json!({"owner":ids::encode(front)}));
    let id = ids::decode(made["sketch"].as_str().unwrap()).unwrap();
    let line = run(&mut s, "sketch.line", json!({"points":[[0,0],[50,0]],"infer":false}))["curves"][0].clone();
    run(&mut s, "sketch.centerline", json!({"curves":[line],"value":true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(front),"set":{"line_group":"0.5"}}));
    for (scale, length) in [("1:4", 12.5), ("1:1", 50.0)] {
        run(&mut s, "drawing.view.edit", json!({"view":ids::encode(front),"set":{"scale":scale}}));
        let shown = settled(&mut s, sheet);
        assert_eq!(bytes(&shown.scene), bytes(&built(&s, sheet).scene));
        let group = cached_sketch_group(&shown.scene, id);
        let [Item::Stroke { path, width_mm, pattern: Some(dashes), .. }] = group.items.as_slice() else { panic!("{group:?}") };
        assert!((path[0].length() - length).abs() < 1e-9);
        assert_eq!(*width_mm, 0.25);
        assert_eq!(dashes.lengths_mm, [6.0, 0.75, 0.125, 0.75]);
        let middle = (dashes.phase_mm + length / 2.0).rem_euclid(7.625);
        assert!((middle - 3.0).abs() < 1e-9, "{scale}: {middle}");
    }
}

/// [`front_and_top`] with the top view placed apart at (300, 220), so it has its label: the session,
/// the sheet and the top view.
fn top_apart() -> (Session, u64, u64) {
    let (mut s, sheet, [_, top]) = front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"place": {"at": [300.0, 220.0]}}}));
    (s, sheet, top)
}

/// A linear dimension on view `view` from `a` to `b` (model mm), `offset` from them: its id.
fn linear_on(s: &mut Session, view: u64, a: [f64; 3], b: [f64; 3], offset: f64) -> u64 {
    let added = run(s, "drawing.dimension.add", json!({"view": ids::encode(view), "kind": {"linear": {"a": a, "b": b}}}));
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    run(s, "drawing.dimension.edit", json!({"dimension": ids::encode(id), "set": {"offset_mm": offset}}));
    id
}

/// The box of `kind` `object` among `shown`'s objects.
fn box_of(shown: &SheetScene, kind: ObjectKind, object: u64) -> Aabb2 {
    shown.objects.iter().find(|o| o.kind == kind && o.object == object).map(|o| o.bounds_mm).unwrap()
}

/// A view's label keeps clear of what is drawn for its view (#17853): with the length of the top
/// view's back edge dimensioned above it, where the label went, the label sits above that dimension,
/// still centred on the view; with a second dimension stacked above the first, above both. `build`
/// and the provider give the same bytes, and `drawing.view.inspect` gives the box the sheet draws.
#[test]
fn a_views_label_sits_above_the_dimensions_over_its_view() {
    let (mut s, sheet, top) = top_apart();
    let alone = box_of(&built(&s, sheet), ObjectKind::ViewLabel, top);
    let near = linear_on(&mut s, top, [0.0, 50.0, 20.0], [100.0, 50.0, 20.0], 6.0);
    let shown = built(&s, sheet);
    let (label, dimension) = (box_of(&shown, ObjectKind::ViewLabel, top), box_of(&shown, ObjectKind::Dimension, near));
    assert!(dimension.overlaps(&alone), "the case: the dimension {dimension:?} is where the label {alone:?} went");
    // Its gap above the dimension, as above a view: the same distance, as where it went alone.
    assert!(
        label.min.y >= dimension.max.y + LABEL_GAP_MM - 1e-9 && (label.center().x - alone.center().x).abs() < 1e-9,
        "{label:?} over {dimension:?}"
    );
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&shown.scene));
    let inspected = run(&mut s, "drawing.view.inspect", json!({"view": ids::encode(top)}));
    let corner = |at: &Value| Vec2::new(at[0].as_f64().unwrap(), at[1].as_f64().unwrap());
    let reported = Aabb2 { min: corner(&inspected["label"]["box_mm"]["min"]), max: corner(&inspected["label"]["box_mm"]["max"]) };
    assert!(reported.min.dist(label.min) < 1e-6 && reported.max.dist(label.max) < 1e-6, "inspect {reported:?}, drawn {label:?}");

    let far = linear_on(&mut s, top, [0.0, 50.0, 20.0], [100.0, 50.0, 20.0], 16.0);
    let shown = built(&s, sheet);
    let label = box_of(&shown, ObjectKind::ViewLabel, top);
    let highest = [near, far].map(|id| box_of(&shown, ObjectKind::Dimension, id).max.y).into_iter().fold(f64::MIN, f64::max);
    assert!(label.min.y > highest, "{label:?} under a dimension reaching {highest}");
}

/// What doesn't lie under a view's label leaves it where it was (#17853): a dimension right of the
/// view, and a note of the view right of the label at its height, don't lift it. A label moved to an
/// offset stays at its offset over a dimension.
#[test]
fn a_views_label_stays_put_beside_dimensions_and_at_its_offset() {
    let (mut s, sheet, top) = top_apart();
    let alone = box_of(&built(&s, sheet), ObjectKind::ViewLabel, top);
    let beside = linear_on(&mut s, top, [100.0, 0.0, 20.0], [100.0, 50.0, 20.0], 6.0);
    let note = id_in(run(&mut s, "drawing.note.add", json!({"anchor": {"view": ids::encode(top)}, "at": [45, 17], "content": "Side"})), "note");
    let shown = built(&s, sheet);
    let noted = box_of(&shown, ObjectKind::Note, note);
    assert!(!box_of(&shown, ObjectKind::Dimension, beside).overlaps(&alone), "the case: beside, not under");
    assert!(!noted.overlaps(&alone) && noted.min.y < alone.max.y && noted.max.y > alone.min.y, "the case: {noted:?} level with {alone:?}");
    assert_eq!(box_of(&shown, ObjectKind::ViewLabel, top), alone);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"label": {"offset": [0.0, 15.0]}}}));
    let moved = box_of(&built(&s, sheet), ObjectKind::ViewLabel, top);
    linear_on(&mut s, top, [0.0, 50.0, 20.0], [100.0, 50.0, 20.0], 6.0);
    assert_eq!(box_of(&built(&s, sheet), ObjectKind::ViewLabel, top), moved);
}

/// A detail view's label keeps clear of the detail's own dimensions, and `drawing.view.inspect` gives
/// the box the sheet draws: both lay the dimensions out through the detail's frame, centred on its
/// region, not on the model (#17853). A detail of the front view's top edge, its region centred 10 mm
/// above the model's middle, with that edge's length dimensioned above the region, where the label went.
#[test]
fn a_detail_views_label_box_is_where_the_sheet_draws_it() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let region = json!({"rectangle": {"min": [-5.0, 10.0], "max": [105.0, 30.0]}});
    let made = run(&mut s, "drawing.view.detail", json!({"parent": ids::encode(front), "boundary": region, "place": {"at": [300.0, 100.0]}}));
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let alone = box_of(&built(&s, sheet), ObjectKind::ViewLabel, detail);
    let near = linear_on(&mut s, detail, [0.0, 0.0, 20.0], [100.0, 0.0, 20.0], 12.0);
    let shown = built(&s, sheet);
    let (label, dimension) = (box_of(&shown, ObjectKind::ViewLabel, detail), box_of(&shown, ObjectKind::Dimension, near));
    assert!(dimension.overlaps(&alone), "the case: the dimension {dimension:?} is where the label {alone:?} went");
    assert!(label.min.y >= dimension.max.y, "{label:?} over {dimension:?}");
    let inspected = run(&mut s, "drawing.view.inspect", json!({"view": ids::encode(detail)}));
    let corner = |at: &Value| Vec2::new(at[0].as_f64().unwrap(), at[1].as_f64().unwrap());
    let reported = Aabb2 { min: corner(&inspected["label"]["box_mm"]["min"]), max: corner(&inspected["label"]["box_mm"]["max"]) };
    assert!(reported.min.dist(label.min) < 1e-6 && reported.max.dist(label.max) < 1e-6, "inspect {reported:?}, drawn {label:?}");
}

/// A rule's K-factor changes the flat pattern: after the change, the plate's flat view is out of date
/// and draws again, beside its base view. A change the flat doesn't show (a sketch: a new world state
/// that adds no body) keeps it, as it keeps every view.
#[test]
fn a_rule_change_draws_the_flat_view_again() {
    let mut s = plate();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let made = |s: &mut Session, command: &str, p: Value| ids::decode(run(s, command, p)["view"].as_str().unwrap()).unwrap();
    let flat = made(&mut s, "drawing.view.flat", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [300, 150]}));
    made(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [100, 150]}));
    settled(&mut s, sheet);
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Note"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "drawing.open", drawing.clone());
    assert!(extract(&mut s, sheet).unwrap().stale.is_empty());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "sheet.manage_rules", json!({"name": "T2", "k_factor": 0.3}));
    run(&mut s, "drawing.open", drawing);
    let stale = extract(&mut s, sheet).unwrap().stale;
    assert!(stale.contains(&flat), "{stale:?}");
    settled(&mut s, sheet);
    assert!(extract(&mut s, sheet).unwrap().stale.is_empty());
}

/// A perforation that isn't cut into the solid leaves the body as it was, but not its flat: the flat view
/// is out of date and draws again, with a circle for each hole the flat pattern counts (#38911).
#[test]
fn an_annotated_perforation_draws_the_flat_view_again() {
    let mut s = plate();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let flat = run(&mut s, "drawing.view.flat", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [300, 150]}));
    let flat = ids::decode(flat["view"].as_str().unwrap()).unwrap();
    let strokes = |shown: &SheetView| shown.scene.groups.iter().find(|g| g.object == flat && g.kind == ObjectKind::View).unwrap().items.len();
    let before = strokes(&settled(&mut s, sheet));
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    let mut last = before;
    for (command, pitch) in [("sheet.perforate", 10), ("timeline.delete", 0)] {
        run(&mut s, "drawing.close", json!({}));
        let count = if pitch > 0 {
            run(&mut s, command, json!({"diameter": 4, "pitch": pitch, "cut": "annotate"}));
            run(&mut s, "sheet.flat_pattern", json!({}))["perforations"][0]["count"].as_u64().unwrap() as usize
        } else {
            let field = s.doc.features.last().unwrap().id;
            run(&mut s, command, json!({"feature": field.to_string()}));
            0
        };
        run(&mut s, "drawing.open", drawing.clone());
        let stale = extract(&mut s, sheet).unwrap().stale;
        assert!(stale.contains(&flat), "{command}: {stale:?}");
        let now = strokes(&settled(&mut s, sheet));
        assert!(now != last && now == before + count, "{command}: {now} strokes, {before} and {count} holes");
        last = now;
    }
}

#[test]
fn centre_annotations_and_view_labels_follow_the_same_moved_view() {
    let (mut s, sheet, [_, top]) = front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"place": {"at": [300.0, 220.0]}}}));
    let line =
        run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(top), "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0}))["line"]
            .as_str()
            .map(|id| ids::decode(id).unwrap())
            .unwrap();
    let before = settled(&mut s, sheet);
    assert_eq!(bytes(&before.scene), bytes(&built(&s, sheet).scene));
    let centre =
        |shown: &SheetView, object, kind| shown.objects.iter().find(|item| item.object == object && item.kind == kind).unwrap().bounds_mm.center();
    let line_before = centre(&before, line, ObjectKind::CentreLine);
    let label_before = centre(&before, top, ObjectKind::ViewLabel);
    let evaluations = s.evaluations;
    run(&mut s, "drawing.view.move", json!({"view": ids::encode(top), "to_mm": [320.0, 230.0]}));
    assert_eq!(s.evaluations, evaluations);
    let moved = settled(&mut s, sheet);
    for (object, kind, old) in [(line, ObjectKind::CentreLine, line_before), (top, ObjectKind::ViewLabel, label_before)] {
        assert!(centre(&moved, object, kind).dist(old + Vec2::new(20.0, 10.0)) < 1e-8);
    }
    assert_eq!(bytes(&moved.scene), bytes(&built(&s, sheet).scene));
    assert!(moved.annotation_failures.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
}

#[test]
fn automatic_centre_marks_and_a_view_label_move_and_undo_together() {
    let (mut s, sheet, front, _, _) = holed();
    let top = s.drawing("test").unwrap().views.iter().find(|view| view.id != front).unwrap().id;
    let view = run(&mut s, "drawing.view.projected", json!({"parent": ids::encode(top), "side": "below", "place": {"at": [300.0, 150.0]}}))["view"]
        .as_str()
        .map(|id| ids::decode(id).unwrap())
        .unwrap();
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(view), "enabled": true}));
    let before = settled(&mut s, sheet);
    let marks = automatic_scene_groups(&before.scene, view);
    assert!(!marks.is_empty());
    let label =
        |shown: &SheetView| shown.objects.iter().find(|item| item.object == view && item.kind == ObjectKind::ViewLabel).unwrap().bounds_mm.center();
    let label_before = label(&before);
    run(&mut s, "drawing.view.move", json!({"view": ids::encode(view), "to_mm": [320.0, 160.0]}));
    let after = settled(&mut s, sheet);
    let delta = Vec2::new(20.0, 10.0);
    assert!(label(&after).dist(label_before + delta) < 1e-8);
    assert_eq!(automatic_scene_groups(&after.scene, view), marks.iter().map(|group| moved(group, delta)).collect::<Vec<_>>());
    assert_eq!(bytes(&after.scene), bytes(&built(&s, sheet).scene));
    assert!(after.annotation_failures.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&before.scene));
}

#[test]
fn centre_line_gaps_follow_dimension_edits_and_survive_svg_export() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"}));
    run(&mut s, "solid.box", json!({"corner":[50,0,0],"length":10,"width":10,"height":20,"body_name":"Post","operation":"new"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let line = run(&mut s, "drawing.center_line.add", json!({"view":ids::encode(front),"a":[50,0,0],"b":[50,0,20],"overshoot_mm":30.0}));
    let line = ids::decode(line["line"].as_str().unwrap()).unwrap();
    let before = settled(&mut s, sheet);
    let original = group_of(&before.scene, line).clone();
    let dimension = top_edge(&mut s, front);
    // Move the short dimension text away so only the painted line crosses at x=150.
    run(&mut s, "drawing.dimension.edit", json!({"dimension":ids::encode(dimension),"set":{"text":{"at":[20.0,0.0]},"override_text":"1"}}));
    let crossing = settled(&mut s, sheet);
    let cut = group_of(&crossing.scene, line);
    let ends = |group: &Group| -> Vec<(f64, f64)> {
        group
            .items
            .iter()
            .map(|item| {
                let Item::Stroke { path, .. } = item else { panic!("expected stroke") };
                (path[0].start().y, path[0].end().y)
            })
            .collect()
    };
    // The view's top edge is at y=155; the dimension line is at y=165. A 1 mm
    // clearance on each side leaves [115,164] and [166,185].
    assert_eq!(ends(cut), vec![(115.0, 164.0), (166.0, 185.0)]);
    assert_eq!(bytes(&crossing.scene), bytes(&built(&s, sheet).scene));
    let svg = run(&mut s, "drawing.export", json!({"sheet":ids::encode(sheet)}));
    let svg = svg["svg"].as_str().unwrap();
    let marker = format!("<g data-object=\"{line}\" data-kind=\"centre_line\">");
    let xml = svg.split_once(&marker).unwrap().1.split_once("</g>").unwrap().0;
    let Item::Stroke { path, .. } = &cut.items[0] else { panic!("expected stroke") };
    let x = path[0].start().x;
    // The A3 sheet is 297 mm high, and SVG reverses the paper y axis. In line group 0.5 (d = 0.25 mm,
    // pattern [6.0, 0.75, 0.125, 0.75], period 7.625 mm), the pieces start 6.125 mm and 3.75 mm into
    // the pattern. Round caps shorten the first dash by one line width about its middle, so the
    // offsets written are 0.125 mm less: 6.0 and 3.625.
    for (d, phase) in [(format!("M{x} 182L{x} 133"), "6"), (format!("M{x} 131L{x} 112"), "3.625")] {
        assert!(
            xml.split("<path ")
                .filter_map(|path| path.split_once('>'))
                .any(|(tag, _)| { tag.contains(&format!("d=\"{d}\"")) && tag.contains(&format!("stroke-dashoffset=\"{phase}\"")) }),
            "{xml}"
        );
    }

    run(&mut s, "drawing.dimension.edit", json!({"dimension":ids::encode(dimension),"set":{"offset_mm":20.0}}));
    let moved = settled(&mut s, sheet);
    assert_eq!(ends(group_of(&moved.scene, line)), vec![(115.0, 174.0), (176.0, 185.0)]);
    assert_eq!(bytes(&moved.scene), bytes(&built(&s, sheet).scene));
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "selection.delete", json!({"items":[{"type":"drawing","drawing":drawing,"object":ids::encode(dimension)}]}));
    let restored = settled(&mut s, sheet);
    assert_eq!(group_of(&restored.scene, line), &original);
}

#[test]
fn centre_line_gap_follows_measured_dimension_text_and_deferred_publication() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let added = run(&mut s, "drawing.center_line.add", json!({"view":ids::encode(front),"a":[0,0,20],"b":[100,0,20],"overshoot_mm":2.0}));
    let line = ids::decode(added["line"].as_str().unwrap()).unwrap();
    let original = group_of(&settled(&mut s, sheet).scene, line).clone();
    let dimension = top_edge(&mut s, front);
    // Dimension line y=153 is parallel to centre line y=155; only its measured text crosses it.
    run(
        &mut s,
        "drawing.dimension.edit",
        json!({"dimension":ids::encode(dimension),"set":{"offset_mm":-2.0,"text":{"at":[0.0,0.0]},"override_text":"WIDE TEXT"}}),
    );
    let accepted = settled(&mut s, sheet);
    let first = group_of(&accepted.scene, line).clone();
    assert_eq!(first.items.len(), 2, "measured text alone cuts the centre line");
    let layout = &s.drawing_scenes.dimensions[&dimension].drawn.layout;
    let text = layout.text_boxes.first().unwrap();
    let left = text.iter().map(|p| p.x).fold(f64::INFINITY, f64::min) + 150.0 - 1.0;
    let right = text.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max) + 150.0 + 1.0;
    let Item::Stroke { path: first_path, .. } = &first.items[0] else { panic!("expected stroke") };
    let Item::Stroke { path: second_path, .. } = &first.items[1] else { panic!("expected stroke") };
    assert!((first_path[0].end().x - left).abs() < 1e-7);
    assert!((second_path[0].start().x - right).abs() < 1e-7);
    assert_eq!(bytes(&accepted.scene), bytes(&built(&s, sheet).scene));
    run(&mut s, "drawing.set", json!({"updates":"deferred"}));
    run(&mut s, "drawing.dimension.edit", json!({"dimension":ids::encode(dimension),"set":{"text":{"at":[100.0,0.0]}}}));
    let held = settled(&mut s, sheet);
    assert_eq!(group_of(&held.scene, line), &first, "deferred sheet keeps its accepted text gap");
    assert_eq!(bytes(&held.scene), bytes(&accepted.scene));
    run(&mut s, "drawing.update", json!({}));
    let updated = settled(&mut s, sheet);
    assert_eq!(group_of(&updated.scene, line), &original, "moving text away restores the stroke");
    assert_eq!(bytes(&updated.scene), bytes(&built(&s, sheet).scene));
}

#[test]
fn centre_marks_draw_on_a_sheet_with_six_hundred_holes() {
    // Paper projection of a 30 by 20 hole grid. Each hole has a nearby dimension
    // stroke and text box. Only its own dimension stroke crosses the mark.
    for paper in ["ansi_b", "a3"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 304, "width": 204, "height": 5}));
        run(&mut s, "drawing.create", json!({"first_sheet_paper":{"size":{"standard":paper}},"omit_first_sheet_title_block":true}));
        let drawing = s.drawing("test").unwrap();
        let sheet = &drawing.sheets[0];
        let mut assembly = assemble_for_test(sheet, drawing.projection, &Set::default(), &[], &[], std::iter::empty::<(u64, Vec2, Drawn)>()).unwrap();
        let view = 42;
        let mut annotations = Vec::new();
        for row in 0..20 {
            for column in 0..30 {
                let centre = Vec2::new(35.0 + 10.0 * f64::from(column), 35.0 + 10.0 * f64::from(row));
                let group = marks::group(view, centre, 2.0, 0.5, drawing.line_group, is_iso_a_sheet(sheet)).unwrap();
                annotations.push(Mark {
                    object: view,
                    view,
                    kind: ObjectKind::CentreMark,
                    group: Some(group),
                    why: None,
                    fonts: Vec::new(),
                    pending: false,
                    rim: None,
                });
                let crossing = centre + Vec2::X;
                assembly.gap_obstacles.lines.push((crossing - Vec2::Y * 0.5, crossing + Vec2::Y * 0.5));
                let text = centre + Vec2::new(3.0, 3.0);
                assembly.gap_obstacles.boxes.push(crate::drawing_dimension_paper::text_box(text, Vec2::X, Vec2::new(1.0, 0.5)));
            }
        }
        assembly.add_centre_annotations(annotations);
        assert!(assembly.annotation_failures.is_empty(), "{paper}: {:?}", assembly.annotation_failures.first());
        let (scene, ..) = assembly.finish().unwrap();
        let groups = automatic_scene_groups(&scene, view);
        assert_eq!(groups.len(), 600, "{paper}");
        assert!(groups.iter().all(|group| group.items.len() == 3), "{paper}: two horizontal pieces and a vertical stroke per hole");
    }
}

#[test]
fn centre_gap_pieces_keep_the_original_dash_phase() {
    use solidcraft_feature_drawing::drawing_centre_mark::{GapCutter, GapObstacles};
    let original = marks::group(42, Vec2::ZERO, 5.0, 2.0, LineGroup::DEFAULT, true).unwrap();
    let obstacles = GapObstacles { lines: vec![(Vec2::new(2.0, -1.0), Vec2::new(2.0, 1.0))], boxes: Vec::new() };
    let cut = marks::cut_gaps(original.clone(), &mut GapCutter::new(&obstacles, 1.0)).unwrap();
    assert_eq!(cut.items.len(), 3);
    let Item::Stroke { pattern: Some(first), .. } = &original.items[0] else { panic!("expected patterned stroke") };
    let Item::Stroke { path, pattern: Some(later), .. } = &cut.items[1] else { panic!("expected second piece") };
    let original_start = Vec2::new(-7.0, 0.0);
    let distance = path[0].start().dist(original_start);
    let period: f64 = first.lengths_mm.iter().sum();
    assert!((later.phase_mm - (first.phase_mm + distance).rem_euclid(period)).abs() < 1e-9);
}

#[test]
fn an_arrow_tip_without_a_painted_dimension_line_does_not_cut_a_centre_line() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let added = run(&mut s, "drawing.center_line.add", json!({"view":ids::encode(front),"a":[0,0,0],"b":[0,0,20],"overshoot_mm":30.0}));
    let line = ids::decode(added["line"].as_str().unwrap()).unwrap();
    let original = group_of(&settled(&mut s, sheet).scene, line).clone();
    let dimension = top_edge(&mut s, front);
    run(&mut s, "drawing.dimension.edit", json!({"dimension":ids::encode(dimension),"set":{"text":{"at":[20.0,0.0]},"override_text":"1"}}));
    let with_dimension = settled(&mut s, sheet);
    assert_eq!(group_of(&with_dimension.scene, line), &original, "the unpainted arrow-tip span is not a dimension-line crossing");
    assert_eq!(bytes(&with_dimension.scene), bytes(&built(&s, sheet).scene));
}

#[test]
fn automatic_centre_mark_gaps_follow_dimension_and_export_the_same_pattern() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"}));
    run(&mut s, "solid.cylinder", json!({"radius":6,"height":52,"base":[50,-1,10],"axis":"Y","operation":"cut","targets":["Block"],"name":"Hole"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view":ids::encode(front),"enabled":true}));
    let original = automatic_scene_groups(&settled(&mut s, sheet).scene, front);
    assert_eq!(original.len(), 1);
    assert_eq!(original[0].items.len(), 2);
    let dimension = top_edge(&mut s, front);
    run(
        &mut s,
        "drawing.dimension.edit",
        json!({"dimension":ids::encode(dimension),"set":{"offset_mm":-3.0,"text":{"at":[20.0,0.0]},"override_text":"1"}}),
    );
    let crossing = settled(&mut s, sheet);
    let groups = automatic_scene_groups(&crossing.scene, front);
    assert_eq!(groups.len(), 1);
    let mark = &groups[0];
    assert_eq!(mark.items.len(), 3, "the vertical stroke is cut into two");
    let vertical: Vec<_> = mark
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Stroke { path, pattern: Some(pattern), .. } if (path[0].start().x - path[0].end().x).abs() < 1e-9 => Some((&path[0], pattern)),
            _ => None,
        })
        .collect();
    assert_eq!(vertical.len(), 2);
    assert!((vertical[0].0.start().y - 145.0).abs() < 1e-8);
    assert!((vertical[0].0.end().y - 151.0).abs() < 1e-8);
    assert!((vertical[1].0.start().y - 153.0).abs() < 1e-8);
    assert!((vertical[1].0.end().y - 155.0).abs() < 1e-8);
    assert!((vertical[0].1.phase_mm - 5.625).abs() < 1e-8);
    assert!((vertical[1].1.phase_mm - 6.0).abs() < 1e-8);
    assert_eq!(bytes(&crossing.scene), bytes(&built(&s, sheet).scene));
    let svg = run(&mut s, "drawing.export", json!({"sheet":ids::encode(sheet)}));
    let svg = svg["svg"].as_str().unwrap();
    let marker = format!("<g data-object=\"{front}\" data-kind=\"centre_mark\">");
    let xml = svg.split_once(&marker).unwrap().1.split_once("</g>").unwrap().0;
    assert!(xml.contains("M150 152L150 146") && xml.contains("M150 144L150 142"), "{xml}");
    // Round caps shorten the first dash by 0.25 mm about its middle, so the offsets written
    // are 0.125 mm less than the pattern's 5.625 and 6.0.
    assert!(xml.contains("stroke-dashoffset=\"5.5\"") && xml.contains("stroke-dashoffset=\"5.875\""), "{xml}");
    run(&mut s, "drawing.dimension.edit", json!({"dimension":ids::encode(dimension),"set":{"offset_mm":-4.0}}));
    let moved = settled(&mut s, sheet);
    assert_ne!(automatic_scene_groups(&moved.scene, front), groups);
    assert_eq!(bytes(&moved.scene), bytes(&built(&s, sheet).scene));
    run(&mut s, "drawing.dimension.edit", json!({"dimension":ids::encode(dimension),"set":{"offset_mm":20.0}}));
    assert_eq!(automatic_scene_groups(&settled(&mut s, sheet).scene, front), original);
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "selection.delete", json!({"items":[{"type":"drawing","drawing":drawing,"object":ids::encode(dimension)}]}));
    assert_eq!(automatic_scene_groups(&settled(&mut s, sheet).scene, front), original);
}

/// A saved automatic rule must not scan host circles when the view names another design,
/// including when the retained view still holds its previous host groups.
#[test]
fn automatic_marks_do_not_scan_or_retain_host_circles_for_another_design() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"}));
    run(&mut s, "solid.cylinder", json!({"radius":6,"height":52,"base":[50,-1,10],"axis":"Y","operation":"cut","targets":["Block"],"name":"Hole"}));
    let (mut s, sheet, [front, top]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    assert_eq!(automatic_scene_groups(&settled(&mut s, sheet).scene, front).len(), 1);
    let excluded = run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": ids::encode(front), "edge": [56,0,10]}));
    let reference = excluded["exclusions"][0]["reference"].clone();
    assert_eq!(excluded["exclusions"][0]["status"], "ok");

    let folder = crate::tests::Folder::new("automatic-centre-another-design");
    let path = folder.path("foreign.sc");
    let mut foreign = Session::default();
    run(&mut foreign, "solid.box", json!({"length":24,"width":12,"height":8,"body_name":"Foreign"}));
    run(&mut foreign, "file.save", json!({"path":path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path":path}));
    assert!(reopened.model.state().body("Foreign").is_some());
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    drawing.sources[0].path = Some(path);
    drawing.validate().unwrap();
    assert!(matches!(s.drawn(&drawing, drawing.sources[0].id), Err(crate::Undrawn::Linked)));
    s.doc_mut().put_drawing(Arc::new(drawing));
    let saved = s.drawing("test").unwrap().to_json().unwrap();
    let why = automatic_mark_candidates(&s, front).err().unwrap().to_string();
    assert!(why.contains("another design"), "{why}");
    let why = s.execute("drawing.auto_center_mark.set", &json!({"view":ids::encode(top),"enabled":true})).err().unwrap().to_string();
    assert!(why.contains("another design"), "{why}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), saved);
    let once = built(&s, sheet);
    let kept = extract(&mut s, sheet).unwrap();
    assert!(automatic_scene_groups(&once.scene, front).is_empty());
    assert!(automatic_scene_groups(&kept.scene, front).is_empty());
    assert!(once.annotation_failures.iter().any(|f| f.view == front && f.reason.contains("another design")));
    assert!(kept.annotation_failures.iter().any(|f| f.view == front && f.reason.contains("another design")));

    for result in [
        run(&mut s, "drawing.auto_center_mark.inspect", json!({"view":ids::encode(front)})),
        run(&mut s, "drawing.auto_center_mark.set", json!({"view":ids::encode(front),"enabled":true})),
    ] {
        let exclusion = &result["exclusions"][0];
        assert_eq!(exclusion["reference"], reference);
        assert_eq!(exclusion["status"], "unmeasurable");
        assert_eq!(exclusion["exact"], false);
        assert!(exclusion.get("candidates").is_none());
        assert!(exclusion["why"].as_str().unwrap().contains("another design"));
        assert!(result["reason"].as_str().unwrap().contains("another design"));
    }
    let included = run(&mut s, "drawing.auto_center_mark.include", json!({"view":ids::encode(front),"reference":reference}));
    assert_eq!(included["changed"], true);
    assert!(included["exclusions"].as_array().unwrap().is_empty());
    run(&mut s, "edit.undo", json!({}));
    let off = run(&mut s, "drawing.auto_center_mark.set", json!({"view":ids::encode(front),"enabled":false}));
    assert_eq!(off["changed"], true);
    assert_eq!(off["enabled"], false);
    assert!(off["exclusions"].as_array().unwrap().is_empty());
}

/// Flat views draw no model edges even when another shown body has circular rims.
#[test]
fn automatic_marks_skip_flat_views_but_scan_ordinary_views() {
    let mut s = plate();
    in_the_model(&mut s, "solid.cylinder", json!({"radius":6,"height":20,"base":[150,0,10],"axis":"Y","operation":"new","body_name":"Pin"}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let flat = ids::decode(
        run(&mut s, "drawing.view.flat", json!({"sheet":"Sheet 1","body":"Plate","scale":"1:2","position_mm":[300,150]}))["view"].as_str().unwrap(),
    )
    .unwrap();
    let base =
        ids::decode(run(&mut s, "drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:2","position_mm":[100,150]}))["view"].as_str().unwrap())
            .unwrap();
    let (marks, lines) = automatic_mark_candidates(&s, flat).unwrap();
    assert!(marks.is_empty() && lines.is_empty());
    assert!(!automatic_mark_candidates(&s, base).unwrap().0.is_empty());
    run(&mut s, "drawing.auto_center_mark.set", json!({"view":ids::encode(base),"enabled":true}));
    assert!(s.execute("drawing.auto_center_mark.set", &json!({"view":ids::encode(flat),"enabled":true})).is_err());
    // A previously saved rule can remain when a view becomes flat.
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    let view = drawing.views.iter_mut().find(|view| view.id == flat).unwrap();
    Arc::make_mut(view).centre_marks = Some(Default::default());
    drawing.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(drawing));
    for scene in [&built(&s, sheet).scene, &settled(&mut s, sheet).scene] {
        assert!(automatic_scene_groups(scene, flat).is_empty());
        assert!(!automatic_scene_groups(scene, base).is_empty());
    }
}

/// A saved view changed to a flat pattern must not reuse its old model-edge annotations.
#[test]
fn saved_centres_do_not_reuse_model_edges_on_a_flat_view() {
    let mut s = plate();
    let drawing_id = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius":6,"height":20,"base":[150,0,10],"axis":"Y","operation":"new","body_name":"Pin"}));
    run(&mut s, "solid.box", json!({"length":20,"width":10,"height":10,"corner":[200,0,0],"operation":"new","body_name":"ReferenceBox"}));
    run(&mut s, "drawing.open", json!({"drawing":drawing_id}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let flat = ids::decode(
        run(&mut s, "drawing.view.flat", json!({"sheet":"Sheet 1","body":"Plate","scale":"1:2","position_mm":[300,150]}))["view"].as_str().unwrap(),
    )
    .unwrap();
    let base =
        ids::decode(run(&mut s, "drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:2","position_mm":[100,150]}))["view"].as_str().unwrap())
            .unwrap();
    let mark = ids::decode(
        run(&mut s, "drawing.center_mark.add", json!({"view":ids::encode(base),"edge":[156,0,10],"overshoot_mm":2.0}))["mark"].as_str().unwrap(),
    )
    .unwrap();
    let line = ids::decode(
        run(&mut s, "drawing.center_line.add", json!({"view":ids::encode(base),"a":[200,0,0],"b":[220,0,0],"overshoot_mm":2.0}))["line"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let shown = settled(&mut s, sheet);
    for id in [mark, line] {
        assert!(shown.scene.groups.iter().any(|g| g.object == id));
    }
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    let flat_kind = drawing.view(flat).unwrap().kind.clone();
    let view = drawing.views.iter_mut().find(|v| v.id == base).unwrap();
    Arc::make_mut(view).kind = flat_kind;
    drawing.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(drawing));
    let once = built(&s, sheet);
    let kept = extract(&mut s, sheet).unwrap();
    for (path, scene, failures) in [("one-shot", &once.scene, &once.annotation_failures), ("cached", kept.scene.as_ref(), &kept.annotation_failures)]
    {
        for id in [mark, line] {
            assert!(!scene.groups.iter().any(|g| g.object == id), "{path} retained model geometry");
            assert!(failures.iter().any(|f| f.object == id && f.reason.contains("flat pattern")), "{path}: {failures:?}");
        }
    }
}

/// [`front_and_top`]'s block with a hole drilled Ø6.8 16 deep down from the middle of its top, and an
/// M8 cosmetic thread 12 deep in it (the feature `Tap`): a thread of its own, so editing it changes
/// no geometry.
fn tapped_front_and_top() -> (Session, u64, [u64; 2]) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [50, 25, 20], "direction": [0, 0, -1], "diameter": 6.8, "depth": 16}));
    run(&mut s, "solid.thread", json!({"face": [53.4, 25, 15], "designation": "M8", "length": 12, "from": [53.4, 25, 20], "name": "Tap"}));
    front_and_top_of(s)
}

/// The arcs of `group`'s strokes of `radius` (paper millimetres).
fn arcs_of(group: &Group, radius: f64) -> usize {
    let segs = group.items.iter().filter_map(|item| match item {
        Item::Stroke { path, .. } => Some(path),
        _ => None,
    });
    segs.flatten().filter(|seg| matches!(seg, Seg2::Arc { radius: r, .. } if (r - radius).abs() < 1e-9)).count()
}

/// A sheet's view draws a cosmetic thread's lines as its snapshot does: from the front, hidden
/// (two root lines and the limit line, dashed); from above, the root's three-quarter arc, radius 2
/// on paper at 1:2. Changing only the thread's depth draws the front view again, with its limit line
/// moved, though the block's geometry is the same.
#[test]
fn a_views_threads_draw_as_its_snapshot_does_and_follow_the_thread() {
    let (mut s, sheet, [front, top]) = tapped_front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "visible_hidden"}}));
    let scene = settled(&mut s, sheet).scene;
    let group = |scene: &Scene, id: u64| scene.groups.iter().find(|g| g.object == id).unwrap().clone();
    let ours = group(&scene, front);
    assert_eq!(arcs_of(&group(&scene, top), 2.0), 1, "{:?}", group(&scene, top));
    let dashed = ours.items.iter().filter(|item| matches!(item, Item::Stroke { pattern: Some(_), .. })).count();
    // The drill's two sides and its floor, its cone's two sides, and the thread's three lines.
    assert!(dashed >= 6, "{ours:?}");
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let p = json!({"view": "front", "scale": "1:2", "position_mm": [150, 150], "scene": true, "visual_style": "visible_hidden"});
    let v = run(&mut s, "drawing.view.snapshot", p);
    let snapped: Scene = serde_json::from_value(v["scene"].clone()).unwrap();
    assert!(same_within(&ours, &snapped.groups[0], 1e-9), "{ours:?} {:?}", snapped.groups[0]);
    assert_eq!(v["threads"].as_array().map(Vec::len), Some(1), "{v}");
    let geometry = s.world_state().unwrap().bodies[0].geometry_key();
    run(&mut s, "timeline.edit", json!({"feature": "Tap", "set": {"length": "8"}}));
    assert_eq!(s.world_state().unwrap().bodies[0].geometry_key(), geometry, "a cosmetic thread changes no geometry");
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let moved = group(&settled(&mut s, sheet).scene, front);
    assert_ne!(bytes_of(&moved), bytes_of(&ours), "the limit line moves with the thread");
    run(&mut s, "drawing.close", json!({}));
    let v = run(
        &mut s,
        "drawing.view.snapshot",
        json!({"view": "front", "scale": "1:2", "position_mm": [150, 150], "scene": true, "visual_style": "visible_hidden"}),
    );
    let snapped: Scene = serde_json::from_value(v["scene"].clone()).unwrap();
    assert!(same_within(&moved, &snapped.groups[0], 1e-9), "{moved:?} {:?}", snapped.groups[0]);
}

/// Two placements of a tapped plate each draw their own thread: two root arcs from above.
#[test]
fn each_placement_of_a_tapped_part_draws_its_thread() {
    let mut s = Session::default();
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "PlateBody"}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "thread": "M8", "depth": 8}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": plate["component"], "translate": [60, 0, 0]}));
    let (mut s, sheet, [_, top]) = front_and_top_of(s);
    let scene = settled(&mut s, sheet).scene;
    let top = scene.groups.iter().find(|g| g.object == top).unwrap();
    assert_eq!(arcs_of(top, 2.0), 2, "{top:?}");
}

/// A shaded block, its front view at 1:1 centred at `at` on the sheet: the session, the sheet and
/// the view.
fn shaded_front(at: [f64; 2]) -> (Session, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "drawing.create", json!({}));
    let p = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": at, "visual_style": "shaded"});
    let id = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    (s, sheet, id)
}

/// The one picture of a sheet's answer.
fn only_picture(answer: &SheetView) -> &SheetPicture {
    let [picture] = &answer.pictures[..] else { panic!("{:?}", answer.pictures) };
    picture
}

/// A step's picture budget of `k` bands: `spent` says so when asked after the `k`th.
fn bands(k: usize) -> impl FnMut() -> bool {
    let mut asked = 0;
    move || {
        asked += 1;
        asked >= k
    }
}

fn broken_part(good: &solidcraft_doc::ModelBody) -> (solidcraft_doc::ModelBody, Arc<std::sync::atomic::AtomicUsize>) {
    failing_part(good, usize::MAX)
}

fn failing_part(good: &solidcraft_doc::ModelBody, failures: usize) -> (solidcraft_doc::ModelBody, Arc<std::sync::atomic::AtomicUsize>) {
    use solidcraft_doc::ModelBody;
    use solidcraft_kernel::{Body, api};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    #[derive(Debug)]
    struct Broken {
        good: ModelBody,
        calls: Arc<AtomicUsize>,
        failures: usize,
    }

    impl api::HeldBody for Broken {
        fn backend(&self) -> api::BackendId {
            api::BackendId("test")
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn export(&self) -> std::result::Result<api::Exported, api::BackendError> {
            Ok(api::Exported { record: self.good.body.try_record().unwrap().clone(), history: None })
        }
        fn tessellate(&self, _: f64, _: Option<f64>) -> Option<std::result::Result<api::HeldMesh, api::BackendError>> {
            if self.calls.fetch_add(1, Relaxed) < self.failures {
                return Some(Err(api::BackendError::Failed("missing boss boundary".into())));
            }
            let mesh = self.good.mesh();
            let point = |v: &Vec3| [v.x, v.y, v.z];
            Some(Ok(api::HeldMesh {
                positions: mesh.positions.iter().map(point).collect(),
                normals: mesh.normals.iter().map(point).collect(),
                triangles: mesh.triangles.clone(),
                tri_face: mesh.tri_face.iter().copied().map(u64::from).collect(),
                edges: mesh.edges.iter().map(|edge| edge.iter().map(point).collect()).collect(),
                edge_faces: mesh.edge_faces.iter().map(|faces| faces.iter().copied().map(u64::from).collect()).collect(),
                ..Default::default()
            }))
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let broken = Broken { good: good.clone(), calls: calls.clone(), failures };
    (ModelBody::new("Broken".into(), Body::held(Arc::new(broken)), 2), calls)
}

/// A shaded view with one failed part, optionally beside a healthy block.
pub(crate) fn shaded_with_failed_part(mixed: bool) -> (Session, u64, u64) {
    let (mut s, sheet, id) = shaded_front([140., 180.]);
    let before = s.model.state();
    let good = before.bodies[0].clone();
    let (bad, _) = broken_part(&good);
    let bodies = if mixed { vec![bad, good] } else { vec![bad] };
    s.model.results.last_mut().unwrap().state = Arc::new(before.with_bodies(bodies));
    (s, sheet, id)
}

#[test]
fn a_successful_mesh_retry_restores_the_shaded_view_and_export_without_an_edit() {
    for mixed in [true, false] {
        let (mut s, sheet, view) = shaded_front([140., 180.]);
        let before = s.model.state();
        let good = before.bodies[0].clone();
        let (part, _) = failing_part(&good, 1);
        let parts = if mixed { vec![part, good] } else { vec![part] };
        s.model.results.last_mut().unwrap().state = Arc::new(before.with_bodies(parts));
        let state = s.world_state().unwrap();
        let missing = bodies(&mut s, &state).0.unwrap();
        assert_eq!(missing.meshes[0].mesh.triangle_count(), 0);
        let first = settled(&mut s, sheet);
        if mixed {
            assert!(matches!(first.views[0].left_out, Some(ViewOmission::Tessellation(_))));
        } else {
            assert!(matches!(first.views[0].status, Status::Failed(_)));
        }
        let params = json!({"sheet": ids::encode(sheet)});
        assert!(s.execute("drawing.export", &params).unwrap_err().to_string().contains("Broken"));
        assert!(Arc::ptr_eq(&missing, &bodies(&mut s, &state).0.unwrap()));

        if mixed {
            state.bodies[0].try_mesh().unwrap();
        } else {
            state.bodies[0].try_mesh_in_place().unwrap();
        }
        assert_eq!(extract(&mut s, sheet).unwrap().stale, [view]);
        let restored = bodies(&mut s, &state).0.unwrap();
        assert!(restored.meshes[0].mesh.triangle_count() > 0);
        let exported = run(&mut s, "drawing.export", params);
        assert!(exported["svg"].as_str().unwrap().contains("<image"));
        let done = settled(&mut s, sheet);
        assert_eq!(done.views[0].status, Status::Drawn);
        assert!(done.views[0].left_out.is_none());
        assert!(only_picture(&done).rows.is_some());
    }
}

#[test]
fn shaded_drawing_view_keeps_healthy_parts_and_shares_a_failure_across_frames() {
    use std::sync::atomic::Ordering::Relaxed;

    let (mut s, sheet, _) = shaded_front([0., 0.]);
    let before = s.world_state().unwrap();
    let good = before.bodies[0].clone();
    let original = bodies(&mut s, &before).0.unwrap();
    // Put the failed part first. Dropping its index would lose the healthy part's picture.
    let (bad, calls) = broken_part(&good);
    let state = Arc::new(before.with_bodies(vec![bad, good]));
    s.model.results.last_mut().unwrap().state = state.clone();
    s.visibility.hidden_bodies.push("Broken".into());

    let scene = bodies(&mut s, &state).0.unwrap();
    assert!(!Arc::ptr_eq(&original, &scene));
    let done = settled(&mut s, sheet);
    assert!(done.views[0].left_out.as_ref().is_some_and(|omitted| omitted.reason().contains("Broken")), "{:?}", done.views);
    assert_eq!(done.views[0].status, Status::Drawn);
    let mut noted = done.views[0].clone();
    noted.why = Some("another view note".into());
    let reason = crate::schema::drawing_scene::SheetSceneView::from(noted).reason.unwrap();
    assert!(reason.contains("another view note") && reason.contains("missing boss boundary"), "{reason}");
    let picture = only_picture(&done);
    assert!(!picture.stale && picture.why.is_none(), "{:?}", picture.why);
    assert!(picture.rows.as_ref().unwrap().as_chunks::<4>().0.iter().any(|px| px[3] != 0));
    for _ in 0..10 {
        let view = extract(&mut s, sheet).unwrap();
        assert!(!view.drawing_pictures);
        assert!(Arc::ptr_eq(&scene, &bodies(&mut s, &state).0.unwrap()));
    }
    let d = s.drawing("test").unwrap();
    let writer = crate::drawing_picture::ViewPictures::new(&s, d, sheet).unwrap();
    let grid = picture.grid;
    let whole = GridWindow { x0: 0, y0: 0, x1: grid.width, y1: grid.height };
    let export = solidcraft_geom::paper::Pictures::rows(&writer, picture.source, &grid, whole).unwrap();
    assert_eq!(picture.rows.as_deref(), Some(export.as_slice()));
    assert_eq!(calls.load(Relaxed), 1);
    assert_eq!(crate::product_scene::extract(&s).unwrap().meshes.len(), 1);
    s.visibility.hidden_bodies.clear();
    assert!(crate::product_scene::extract(&s).unwrap_err().to_string().contains("Broken"));
    assert_eq!(calls.load(Relaxed), 2);
}

#[test]
fn drawing_view_caches_an_extraction_error_even_after_a_good_scene() {
    let (mut s, _, _) = shaded_front([0., 0.]);
    let before = s.world_state().unwrap();
    let (scene, looks) = bodies(&mut s, &before);
    assert!(scene.is_ok());
    let state = Arc::new(before.with_bodies(before.bodies.clone()));
    let result = s.model.results.last_mut().unwrap();
    result.state = state.clone();
    result.stale = true;
    for _ in 0..2 {
        let (scene, kept) = bodies(&mut s, &state);
        assert!(scene.is_err());
        assert!(Arc::ptr_eq(&looks, &kept));
        let cached = s.drawing_scenes.bodies.as_ref().unwrap();
        assert!(Arc::ptr_eq(&state, &cached.state) && cached.scene.is_err());
    }
}

/// A shaded view's picture is drawn after its lines, one band a step on a budget of one band, and
/// handed on only once whole: until then it has no rows and the answer says a picture is being
/// drawn. At the sheet's corner, so its frame is the export's, its rows are the export's on the same
/// grid, byte for byte.
#[test]
fn a_shaded_views_picture_is_drawn_a_band_a_step_and_handed_on_whole() {
    let (mut s, sheet, id) = shaded_front([0.0, 0.0]);
    let mut answer = extract(&mut s, sheet).unwrap();
    assert!(answer.pictures.is_empty() && !answer.drawing_pictures, "no picture before its view is drawn");
    while !answer.stale.is_empty() {
        assert!(step(&mut s), "its picture waits after its lines");
        answer = extract(&mut s, sheet).unwrap();
    }
    let picture = only_picture(&answer);
    assert_eq!((picture.source, picture.view, picture.rows.is_none(), picture.stale), (id, id, true, true));
    assert!(answer.drawing_pictures);
    let mut bands = 0;
    while step_within(&mut s, &mut self::bands(1)) {
        bands += 1;
        assert!(bands < 100_000, "the picture never finished");
        let now = extract(&mut s, sheet).unwrap();
        assert!(only_picture(&now).rows.is_none() && now.drawing_pictures, "never half a picture");
    }
    let done = extract(&mut s, sheet).unwrap();
    let picture = only_picture(&done);
    assert!(bands > 1 && !done.drawing_pictures && !picture.stale && picture.why.is_none(), "{bands} {picture:?}");
    let grid = picture.grid;
    assert_eq!(grid.pitch, 25.4 / DEFAULT_DPI);
    let rows = picture.rows.clone().unwrap();
    let d = s.drawing("test").unwrap().clone();
    let whole = GridWindow { x0: 0, y0: 0, x1: grid.width, y1: grid.height };
    let pictures = crate::drawing_picture::ViewPictures::new(&s, &d, sheet).unwrap();
    let export = solidcraft_geom::paper::Pictures::rows(&pictures, id, &grid, whole).unwrap();
    assert!(*rows == export[..], "the window's pixels are the export's");
    assert!(!step(&mut s));
}

/// Keep z <= 10. The underside pocket at the centre reaches z=14, so the section
/// sees through it but the uncut top would cover it. The pocket near x=15 stops
/// at z=5, leaving a hidden edge under the opaque top of the cut block.
#[test]
fn a_shaded_section_uses_cut_pixels_and_inherits_its_parent_style() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    for (x, width, height) in [(30, 40, 15), (10, 10, 6)] {
        let p = json!({"corner": [x, 20, -1], "length": width, "width": 10, "height": height, "operation": "cut", "targets": ["Block"]});
        run(&mut s, "solid.box", p);
    }
    run(&mut s, "appearance.assign", json!({"bodies": ["Block"], "color": "#2575d6"}));
    run(&mut s, "drawing.create", json!({}));
    let p = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [180, 200], "visual_style": "shaded_visible"});
    let parent = run(&mut s, "drawing.view.base", p)["view"].clone();
    let line = json!({"kind": "full", "points": [[-5, 10], [105, 10]], "arrows": "right"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": parent, "line": line, "place": {"at": [180, 80]}}));
    let cut = ids::decode(section["view"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    for style in ["shaded_visible", "shaded_visible_hidden", "visible", "unlit_visible", "shaded"] {
        run(&mut s, "drawing.view.edit", json!({"view": parent, "set": {"visual_style": style}}));
        let page = settled(&mut s, sheet);
        let group = page.scene.groups.iter().find(|g| g.object == cut && g.kind == ObjectKind::View).unwrap();
        let dashed = group.items.iter().any(|item| matches!(item, Item::Stroke { pattern: Some(_), .. }));
        assert_eq!(dashed, style == "shaded_visible_hidden", "{style}");
        let d = s.drawing("test").unwrap().clone();
        let pictures = crate::drawing_picture::ViewPictures::new(&s, &d, sheet).unwrap();
        if style == "visible" {
            assert!(page.pictures.is_empty() && !pictures.has(cut));
            continue;
        }
        let picture = picture_of(&page, cut);
        assert!(!picture.stale && picture.why.is_none(), "{style}");
        let grid = picture.grid;
        let rows = picture.rows.as_deref().unwrap();
        let pixel = |x: usize| {
            let i = (grid.height as usize / 2 * grid.width as usize + x) * 4;
            &rows[i..i + 4]
        };
        assert_eq!(pixel(grid.width as usize / 2)[3], 0, "{style}: pocket exposed by the cut");
        let solid = pixel(grid.width as usize / 8);
        assert!(solid[3] == 255 && solid[2] > solid[0], "{style}: {solid:?}");
        if style == "unlit_visible" {
            assert_eq!(solid, &[37, 117, 214, 255]);
        }
        let all = GridWindow { x0: 0, y0: 0, x1: grid.width, y1: grid.height };
        let export = solidcraft_geom::paper::Pictures::rows(&pictures, cut, &grid, all).unwrap();
        assert!(rows == export.as_slice(), "{style}: the page and the writer differ");
    }
}

/// The top face was picked at x=5. Both cuts remove that point and leave
/// the original top only to the right of x=50. The cap keeps the body colour.
#[test]
fn a_shaded_section_keeps_the_colour_of_a_face_picked_in_the_removed_half() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Block"], "color": "#2575d6"}));
    run(&mut s, "appearance.assign", json!({"faces": [[5, 25, 20]], "color": "#e56d28"}));
    run(&mut s, "drawing.create", json!({}));
    let p = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:2", "position_mm": [150, 200], "visual_style": "unlit_visible"});
    let parent = run(&mut s, "drawing.view.base", p)["view"].clone();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let mut cuts = Vec::new();
    for (kind, points, x) in
        [("half", json!([[-10, 10], [50, 10], [50, 30]]), 120), ("offset", json!([[-10, 10], [50, 10], [50, 30], [110, 30]]), 260)]
    {
        let line = json!({"kind": kind, "points": points, "arrows": "right"});
        let made = run(&mut s, "drawing.view.section", json!({"parent": parent, "line": line, "place": {"at": [x, 80]}}));
        cuts.push((kind, ids::decode(made["view"].as_str().unwrap()).unwrap()));
    }
    let page = settled(&mut s, sheet);
    let export = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet), "format": "svg"}));
    for (kind, cut) in cuts {
        let picture = picture_of(&page, cut);
        let pixels = picture.rows.as_deref().unwrap();
        let width = picture.grid.width as usize;
        let at = |x| {
            let i = (picture.grid.height as usize / 2 * width + x) * 4;
            &pixels[i..i + 4]
        };
        let samples = [at(width / 4), at(3 * width / 4)];
        assert!(samples.iter().any(|p| *p == [229, 109, 40, 255]), "{kind} lost its painted top: {samples:?}");
        assert!(samples.iter().any(|p| *p == [37, 117, 214, 255]), "{kind} painted its cap: {samples:?}");
        let png = shaded_svg_image(&export, cut);
        let image = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (picture.grid.width, picture.grid.height));
        assert!(image.as_raw().as_slice() == pixels, "{kind} on the page and in the SVG");
    }
}

/// The PNG a writer embedded under this view's lines.
fn shaded_svg_image(export: &Value, view: u64) -> Vec<u8> {
    let marker = format!("<g data-object=\"{view}\" data-kind=\"view\">");
    let group = export["svg"].as_str().unwrap().split_once(&marker).unwrap().1.split_once("</g>").unwrap().0;
    let image = group.split_once("data:image/png;base64,").unwrap().1.split_once('"').unwrap().0;
    solidcraft_doc::canvas::base64_decode(image).unwrap()
}

fn shaded_section() -> (Session, u64, u64) {
    let (mut s, sheet, front) = shaded_front([180.0, 200.0]);
    let line = json!({"kind": "full", "points": [[-5, 10], [135, 10]], "arrows": "right"});
    let made = run(&mut s, "drawing.view.section", json!({"parent": ids::encode(front), "line": line, "place": {"at": [180, 80]}}));
    let cut = ids::decode(made["view"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(cut), "set": {"visual_style": "shaded_visible"}}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "visible"}}));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    (s, sheet, cut)
}

/// The accepted section is 120 mm long. The checkpoint restores a shorter
/// model while the drawing stays open. Its new cut must wait for update.
#[test]
fn a_deferred_shaded_section_exports_the_cut_that_supplied_its_lines() {
    let (mut s, sheet, cut) = shaded_section();
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    let block = s.doc.features[0].id;
    in_the_model(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"length": 120}}));
    run(&mut s, "drawing.update", json!({}));
    settled(&mut s, sheet);
    let svg = json!({"sheet": ids::encode(sheet), "format": "svg"});
    let accepted = shaded_svg_image(&run(&mut s, "drawing.export", svg.clone()), cut);
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    assert!(settled(&mut s, sheet).stale.contains(&cut));
    let mut copy = s.scratch_as_shown();
    for source in [&mut copy, &mut s] {
        let held = run(source, "drawing.export", svg.clone());
        assert!(shaded_svg_image(&held, cut) == accepted, "the held lines and pixels belong to the same cut");
    }
    run(&mut s, "drawing.update", json!({}));
    let updated = run(&mut s, "drawing.export", svg);
    assert!(shaded_svg_image(&updated, cut) != accepted, "the updated section follows the shorter model");
}

/// Closing drops all cut geometry. Held lines remain exportable as DXF, but
/// drawing their pixels requires a fresh cut even with the very same model.
#[test]
fn closing_a_shaded_section_releases_its_cut_and_requires_a_redraw_for_pixels() {
    let (mut s, sheet, cut) = shaded_section();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.update", json!({}));
    let before = settled(&mut s, sheet);
    let last = picture_of(&before, cut).rows.clone().unwrap();
    let owners = s.drawing_scenes.views[&cut].drawn.owners.as_ref().unwrap();
    let state = Arc::downgrade(owners.picture.as_ref().unwrap().section.as_ref().unwrap());
    run(&mut s, "drawing.close", json!({}));
    assert!(state.upgrade().is_none(), "the closed drawing must release its section model");
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let held = extract(&mut s, sheet).unwrap();
    assert!(held.stale.contains(&cut) && picture_of(&held, cut).stale);
    let svg = json!({"sheet": ids::encode(sheet), "format": "svg"});
    let why = s.execute("drawing.export", &svg).unwrap_err().to_string();
    assert!(why.contains("drawing.update"), "{why}");
    let dxf = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet), "format": "dxf"}));
    assert_eq!(dxf["report"]["pictures_left_out"], 1);
    run(&mut s, "drawing.update", json!({}));
    let current = settled(&mut s, sheet);
    let picture = picture_of(&current, cut);
    assert!(!picture.stale && picture.rows.as_deref() == Some(last.as_ref()));
    assert!(!shaded_svg_image(&run(&mut s, "drawing.export", svg), cut).is_empty());
}

/// A deferred drawing closed and opened again holds its lines without the model they were drawn from.
/// An edit in between that leaves a view as it was doesn't stop its export: a through hole made deeper
/// than the block, and a blind hole from above made deeper, which the front view doesn't show. The
/// picture is the one from before. One that changes the view does: its lines are of the block at
/// 100 mm, and no model of that is left to shade.
#[test]
fn a_shaded_view_still_right_after_closing_exports_and_one_out_of_date_is_refused() {
    let hole = |depth: f64| json!({"position": [30, 25, 20], "direction": [0, 0, -1], "diameter": 12, "depth": depth});
    for style in ["shaded", "shaded_visible"] {
        for (depth, feature, set, right) in
            [(20.0, "Hole", json!({"depth": 25}), true), (8.0, "Hole", json!({"depth": 12}), true), (20.0, "Block", json!({"length": 120}), false)]
        {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
            run(&mut s, "solid.hole", hole(depth));
            let feature = if feature == "Hole" { s.doc.features.last() } else { s.doc.features.first() }.unwrap().id;
            run(&mut s, "drawing.create", json!({"name": "D1"}));
            let view = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [150, 150], "visual_style": style});
            let view = ids::decode(run(&mut s, "drawing.view.base", view)["view"].as_str().unwrap()).unwrap();
            let svg = json!({"sheet": "Sheet 1", "format": "svg"});
            let before = shaded_svg_image(&run(&mut s, "drawing.export", svg.clone()), view);
            run(&mut s, "drawing.set", json!({"updates": "deferred"}));
            run(&mut s, "drawing.close", json!({}));
            run(&mut s, "timeline.edit", json!({"feature": feature.to_string(), "set": set}));
            run(&mut s, "drawing.open", json!({"drawing": "D1"}));
            if right {
                assert_eq!(shaded_svg_image(&run(&mut s, "drawing.export", svg), view), before, "{style} {set}");
            } else {
                let why = refused(&mut s, "drawing.export", svg.clone());
                assert!(why.contains("Run drawing.update before exporting"), "{style}: {why}");
                run(&mut s, "drawing.update", json!({}));
                assert_ne!(shaded_svg_image(&run(&mut s, "drawing.export", svg), view), before, "{style}");
            }
        }
    }
}

/// A saved cut that keeps nothing still has no picture, on the page or in an export.
/// Its parent's picture is unaffected.
#[test]
fn an_uncut_section_view_draws_no_picture() {
    use solidcraft_doc::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
    let (mut s, sheet, front) = shaded_front([200.0, 150.0]);
    let mut d = (**s.drawing("test").unwrap()).clone();
    let cut = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(13046)).unwrap();
    // Keep z <= -1, strictly outside the block at z=0..20.
    let ends = vec![cad_values::Vec2::new(-60.0, -1.0), cad_values::Vec2::new(60.0, -1.0)];
    let line = CuttingLine::new(SectionKind::Full, ends, ArrowSide::Right).unwrap();
    let (kind, place) = (ViewKind::Section { parent: front, line }, ViewPlace::At([200.0, 60.0]));
    let view = View {
        id: cut,
        sheet,
        kind,
        place,
        settings: ViewOverrides::default(),
        reference_shown_percent: 0.0,
        label: None,
        centre_marks: None,
        rotation: 0.0,
        breaks: None,
        name: String::new(),
    };
    d.add_views([Arc::new(view)]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    extract(&mut s, sheet).unwrap();
    let mut steps = 0;
    while step(&mut s) {
        steps += 1;
        assert!(steps < 100_000, "the sheet never settled");
    }
    let answer = extract(&mut s, sheet).unwrap();
    assert_eq!(answer.pictures.iter().map(|picture| picture.view).collect::<Vec<_>>(), [front]);
    let d = s.drawing("test").unwrap().clone();
    let pictures = crate::drawing_picture::ViewPictures::new(&s, &d, sheet).unwrap();
    assert!(pictures.has(front) && !pictures.has(cut));
}

/// A flat pattern view draws only lines, even set to shaded: the sheet page's pictures and an
/// export's leave it out, and the shaded base view beside it has its picture.
#[test]
fn a_shaded_flat_pattern_view_draws_no_picture() {
    let mut s = plate();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let made = |s: &mut Session, command: &str, p: Value| ids::decode(run(s, command, p)["view"].as_str().unwrap()).unwrap();
    let flat = made(&mut s, "drawing.view.flat", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [300, 150]}));
    let base = made(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [100, 150], "visual_style": "shaded"}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(flat), "set": {"visual_style": "shaded"}}));
    extract(&mut s, sheet).unwrap();
    let mut steps = 0;
    while step(&mut s) {
        steps += 1;
        assert!(steps < 100_000, "the sheet never settled");
    }
    let answer = extract(&mut s, sheet).unwrap();
    assert_eq!(answer.pictures.iter().map(|picture| picture.view).collect::<Vec<_>>(), [base]);
    let d = s.drawing("test").unwrap().clone();
    let pictures = crate::drawing_picture::ViewPictures::new(&s, &d, sheet).unwrap();
    assert!(pictures.has(base) && !pictures.has(flat));
}

/// A move draws no picture again: the same rows, current, on a grid moved by exactly the offset.
/// A design change that leaves the bodies as they look (a sheet added) keeps them too.
#[test]
fn a_moved_view_keeps_its_picture() {
    let (mut s, sheet, id) = shaded_front([200.0, 150.0]);
    let before = settled(&mut s, sheet);
    let (was, rows) = (only_picture(&before).grid, only_picture(&before).rows.clone().unwrap());
    let projections = s.drawing_scenes.projections;
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(id), "set": {"place": {"at": [210.0, 160.0]}}}));
    run(&mut s, "drawing.sheet.add", json!({}));
    let after = settled(&mut s, sheet);
    let picture = only_picture(&after);
    assert_eq!(s.drawing_scenes.projections, projections);
    assert!(Arc::ptr_eq(picture.rows.as_ref().unwrap(), &rows) && !picture.stale);
    assert!((picture.grid.x0 - was.x0 - 10.0).abs() < 1e-9 && (picture.grid.y0 - was.y0 - 10.0).abs() < 1e-9, "{:?}", picture.grid);
    assert_eq!((picture.grid.width, picture.grid.height, picture.grid.pitch), (was.width, was.height, was.pitch));
}

/// The last picture shows, stale, until the new one is whole: here after a model edit, made with the
/// drawing closed, which kept it.
#[test]
fn an_edited_model_shows_the_last_picture_stale_until_the_new_one_is_done() {
    let (mut s, sheet, _) = shaded_front([200.0, 150.0]);
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let last = only_picture(&settled(&mut s, sheet)).rows.clone().unwrap();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 60, "height": 15, "corner": [60, -5, 10], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "drawing.open", drawing);
    let mut answer = extract(&mut s, sheet).unwrap();
    while answer.drawing_pictures || !answer.stale.is_empty() {
        let picture = only_picture(&answer);
        assert!(picture.stale && Arc::ptr_eq(picture.rows.as_ref().unwrap(), &last), "the last picture shows until the new one");
        step(&mut s);
        answer = extract(&mut s, sheet).unwrap();
    }
    let picture = only_picture(&answer);
    assert!(!picture.stale && **picture.rows.as_ref().unwrap() != *last, "a new picture");
}

/// A picture is drawn again when its bodies' colours change, though its lines aren't: a checkpoint
/// gone back to with the drawing open gives back the block's first colour, and its first pixels.
#[test]
fn a_colour_taken_back_draws_the_picture_again_and_not_its_lines() {
    let (mut s, sheet, _) = shaded_front([200.0, 150.0]);
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let first = only_picture(&settled(&mut s, sheet)).rows.clone().unwrap();
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Block"], "color": "#20a080"}));
    run(&mut s, "drawing.open", drawing);
    let green = only_picture(&settled(&mut s, sheet)).rows.clone().unwrap();
    assert!(*green != *first);
    let projections = s.drawing_scenes.projections;
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    let answer = extract(&mut s, sheet).unwrap();
    assert!(answer.stale.is_empty() && answer.drawing_pictures && only_picture(&answer).stale, "the lines are as they were, the picture isn't");
    let back = settled(&mut s, sheet);
    assert_eq!(s.drawing_scenes.projections, projections);
    assert!(**only_picture(&back).rows.as_ref().unwrap() == *first && !only_picture(&back).stale);
}

/// A picture is drawn again on its new grid when its sheet's dpi changes, though its lines aren't:
/// until then it shows stale, never as current pixels at the old dpi, which the export no longer uses.
#[test]
fn a_new_dpi_draws_the_picture_again_on_its_grid() {
    let (mut s, sheet, _) = shaded_front([200.0, 150.0]);
    assert_eq!(only_picture(&settled(&mut s, sheet)).grid.pitch, 25.4 / DEFAULT_DPI);
    let projections = s.drawing_scenes.projections;
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "dpi": DEFAULT_DPI / 2.0}));
    let answer = extract(&mut s, sheet).unwrap();
    assert!(answer.stale.is_empty() && answer.drawing_pictures && only_picture(&answer).stale, "the lines are as they were, the picture isn't");
    let after = settled(&mut s, sheet);
    let picture = only_picture(&after);
    assert_eq!(s.drawing_scenes.projections, projections, "no lines drawn again");
    assert!(!picture.stale && picture.why.is_none() && picture.grid.pitch == 25.4 / (DEFAULT_DPI / 2.0), "{:?}", picture.grid);
}

/// A picture asked for is dropped once its view changes: the next one is drawn for the view as it
/// is, and the half-drawn one is never handed on.
#[test]
fn a_view_edited_while_its_picture_is_drawn_draws_it_again() {
    let (mut s, sheet, id) = shaded_front([200.0, 150.0]);
    let mut answer = extract(&mut s, sheet).unwrap();
    while !answer.stale.is_empty() {
        step(&mut s);
        answer = extract(&mut s, sheet).unwrap();
    }
    step_within(&mut s, &mut bands(1));
    assert!(s.drawing_scenes.picturing.is_some(), "a picture is being drawn");
    let full = only_picture(&answer).grid;
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(id), "set": {"scale": "1:2"}}));
    let half = settled(&mut s, sheet);
    let picture = only_picture(&half);
    assert!(!picture.stale && picture.rows.is_some() && s.drawing_scenes.picturing.is_none());
    assert_eq!((picture.grid.width, picture.grid.height), (full.width.div_ceil(2), full.height.div_ceil(2)), "{full:?} {:?}", picture.grid);
}

/// A step draws a picture's bands until its budget is spent, never more than the band it was spent
/// in: on a budget of `k` bands, `k` a step, so the picture takes its bands divided by `k` steps,
/// rounded up, and its pixels are the same whatever the budget.
#[test]
fn a_step_draws_a_pictures_bands_within_its_budget() {
    let drawn = |k: usize| {
        let (mut s, sheet, _) = shaded_front([200.0, 150.0]);
        let mut answer = extract(&mut s, sheet).unwrap();
        while !answer.stale.is_empty() {
            step(&mut s);
            answer = extract(&mut s, sheet).unwrap();
        }
        let mut each = Vec::new();
        loop {
            let before = s.drawing_scenes.bands;
            let more = step_within(&mut s, &mut bands(k));
            each.push(s.drawing_scenes.bands - before);
            if !more {
                break;
            }
            assert!(each.len() < 100_000, "the picture never finished");
        }
        (each, only_picture(&extract(&mut s, sheet).unwrap()).rows.clone().unwrap())
    };
    let (one, rows) = drawn(1);
    let work: usize = one.iter().sum();
    assert!(work > 2 && one.iter().all(|n| *n == 1), "{one:?}");
    for k in [2, 3] {
        let (each, same) = drawn(k);
        assert_eq!(each.iter().sum::<usize>(), work, "the same bands, {k} a step");
        assert!(each.iter().all(|n| *n <= k), "never past its budget: {each:?}");
        assert_eq!(each.len(), work.div_ceil(k), "{each:?}");
        assert!(*same == *rows, "the same pixels");
    }
}

/// A view's pictures share one pixel-test limit on the page, as in the files: on a limit the first
/// fits and the two don't, the reference parts' picture, set up first, is drawn, and the model's is
/// refused with the files' message. Refused, it is current, so it isn't tried again.
#[test]
fn a_views_second_picture_is_refused_past_its_limit() {
    let page = |limit: Option<u64>| {
        let (mut design, over) = under_and_over();
        run(&mut design, "occurrence.bom_type", json!({"occurrence": over, "bom_type": "reference"}));
        let (mut s, sheet, [front, _]) = front_and_top_of(design);
        let set = json!({"visual_style": "shaded", "reference_style": "shaded", "reference_shown_percent": 100});
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": set}));
        s.drawing_scenes.max_pixel_tests = limit;
        let answer = settled(&mut s, sheet);
        let tests: u64 = s.drawing_scenes.views[&front].pixels.values().map(|p| p.tests).sum();
        let pictures: Vec<SheetPicture> = answer.pictures.iter().filter(|p| p.view == front).cloned().collect();
        (front, tests, pictures)
    };
    let (front, both, pictures) = page(None);
    assert!(pictures.len() == 2 && pictures.iter().all(|p| p.rows.is_some() && p.why.is_none()), "within the renderer's limit: {pictures:?}");
    let limit = both - 1;
    let (_, _, pictures) = page(Some(limit));
    let [under, model] = &pictures[..] else { panic!("{pictures:?}") };
    assert!(under.source != front && under.rows.is_some() && under.why.is_none() && !under.stale, "{under:?}");
    assert_eq!((model.source, model.rows.is_none(), model.stale), (front, true, false), "{model:?}");
    assert_eq!(model.why.as_deref(), Some(over_budget(limit).as_str()));
}

/// Once a shaded view's lines are drawn, `begin` hands on its picture's setup to do beside the
/// window, its triangles placed there too, and `step` then only draws its bands. A setup done for a
/// design changed since is dropped and asked for again; once one is taken, `begin` has nothing more,
/// and the picture is the one `step` alone draws.
#[test]
fn a_pictures_setup_is_a_job_beside_the_window() {
    let (mut s, sheet, _) = shaded_front([200.0, 150.0]);
    let mut answer = extract(&mut s, sheet).unwrap();
    while !answer.stale.is_empty() {
        let done = begin(&mut s).unwrap().run();
        assert!(finish(&mut s, done));
        answer = extract(&mut s, sheet).unwrap();
    }
    let job = begin(&mut s).expect("its picture's setup");
    assert!(matches!(job.0, Work::Picture(_)) && s.drawing_scenes.picturing.is_none());
    run(&mut s, "drawing.sheet.add", json!({}));
    let done = std::thread::spawn(move || job.run()).join().unwrap();
    assert!(!finish(&mut s, done) && s.drawing_scenes.picturing.is_none(), "set up for the design before");
    extract(&mut s, sheet).unwrap();
    let done = begin(&mut s).expect("asked for again").run();
    assert!(finish(&mut s, done) && s.drawing_scenes.picturing.as_ref().is_some_and(|p| !p.rows.preparing()), "its triangles placed");
    assert!(begin(&mut s).is_none(), "set up: its bands are step's");
    let rows = only_picture(&settled(&mut s, sheet)).rows.clone().unwrap();
    let (mut alone, sheet, _) = shaded_front([200.0, 150.0]);
    assert!(*only_picture(&settled(&mut alone, sheet)).rows.clone().unwrap() == *rows, "the pixels step alone draws");
}

/// The kind of work the provider does next on the sheet last extracted ([`Next`]), or none.
fn next_kind(s: &mut Session) -> Option<&'static str> {
    let (d, on, state) = drawable(s)?;
    next(s, &d, &on, &state).map(|next| match next {
        Next::View(..) => "view",
        Next::Dimensions(_) => "dimensions",
        Next::Fills => "fills",
        Next::Sketches => "sketches",
        Next::Images => "images",
        Next::PictureSetup(_) => "picture setup",
        Next::Bands => "bands",
    })
}

/// The kinds of work taken as the window's tick takes them, until none waits, each listed once in a
/// row: [`begin`]'s job when it hands one out, which must be of the next kind, or else a [`step`].
fn taken(s: &mut Session) -> Vec<&'static str> {
    let mut kinds: Vec<&'static str> = Vec::new();
    for _ in 0..10_000 {
        let Some(kind) = next_kind(s) else { return kinds };
        match begin(s) {
            Some(job) => {
                let handed = match job.0 {
                    Work::View(_) => "view",
                    Work::Picture(_) => "picture setup",
                    Work::Image(_) => "images",
                };
                assert_eq!(handed, kind, "begin hands out the next work");
                assert!(finish(s, job.run()));
            }
            None => {
                assert!(matches!(kind, "dimensions" | "fills" | "sketches" | "images" | "bands"), "begin hands out no {kind} work");
                step(s);
            }
        }
        if kinds.last() != Some(&kind) {
            kinds.push(kind);
        }
    }
    panic!("the work never ended: {kinds:?}");
}

/// `begin` and `step` take the provider's work in its one order ([`Next`], #5624): views out of date,
/// then dimensions, then fills and sketches, then a picture's setup, then its bands, and `begin` hands
/// out only the long kinds.
/// A dimension edited, a new sheet sketch with a fill and a new dpi leave all four waiting together:
/// the dimension is read first, then the fill, then the sketch, and `begin` hands out nothing until
/// they are.
#[test]
fn begin_and_step_take_the_work_in_one_order() {
    let (mut s, sheet, id) = shaded_front([200.0, 150.0]);
    let dimension = top_edge(&mut s, id);
    extract(&mut s, sheet).unwrap();
    // A view's job reads its dimensions with its lines.
    assert_eq!(taken(&mut s), ["view", "picture setup", "bands"]);
    let made = run(&mut s, "drawing.sketch.create", json!({"owner": ids::encode(sheet)}));
    let sketch = made["sketch"].clone();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [15, 10], "p1": [55, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let boundary = run(&mut s, "drawing.fill.profiles", json!({"sketch": sketch}))["fill_profiles"]["boundaries"][0].clone();
    run(&mut s, "drawing.sketch.fill", json!({"sketch": sketch, "boundary": boundary, "paint": {"kind": "solid"}}));
    run(&mut s, "drawing.dimension.edit", json!({"dimension": ids::encode(dimension), "set": {"offset_mm": 20.0}}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "dpi": DEFAULT_DPI / 2.0}));
    let answer = extract(&mut s, sheet).unwrap();
    assert!(answer.stale.is_empty() && !answer.stale_dimensions.is_empty() && answer.drawing_pictures, "a dimension and the picture wait");
    assert!(!answer.stale_fills.is_empty() && !answer.stale_sketches.is_empty(), "a fill and a sketch wait");
    assert_eq!(taken(&mut s), ["dimensions", "fills", "sketches", "picture setup", "bands"]);
}

/// An image placed beside a shaded view takes its turn before the view's picture ([`Next::Images`],
/// #18413): its decode is [`begin`]'s job and its rows are [`step`]'s, then the picture is set up.
#[test]
fn an_image_takes_its_turn_before_the_pictures() {
    let folder = crate::tests::Folder::new("page-image-order");
    let (mut s, sheet, _) = shaded_front([200.0, 150.0]);
    extract(&mut s, sheet).unwrap();
    assert_eq!(taken(&mut s), ["view", "picture setup", "bands"]);
    place_image(&mut s, &folder, &crate::drawing_pictures::tests::red_blue(), sheet, [10.0, 20.0, 60.0, 45.0]);
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "dpi": DEFAULT_DPI / 2.0}));
    extract(&mut s, sheet).unwrap();
    assert_eq!(taken(&mut s), ["images", "picture setup", "bands"]);
}

/// A view of lines hands no picture, nothing waits for one, and no bodies are read for pictures.
#[test]
fn a_view_of_lines_hands_no_picture() {
    let (mut s, sheet, _) = front_and_top();
    let answer = settled(&mut s, sheet);
    assert!(answer.pictures.is_empty() && !answer.drawing_pictures && s.drawing_scenes.bodies.is_none());
}

/// A picture past the page's pixels is drawn at the sheet's dpi divided by the least whole number
/// that fits: at 2400 dpi, the 100 by 20 mm view is 17.9 million pixels, so it is drawn at 1200. The
/// grid is handed on before the picture is drawn, so its lines are all this needs.
#[test]
fn a_fine_sheet_draws_the_page_picture_coarser() {
    let (mut s, sheet, _) = shaded_front([200.0, 150.0]);
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "dpi": 2400}));
    let mut answer = extract(&mut s, sheet).unwrap();
    while !answer.stale.is_empty() {
        step(&mut s);
        answer = extract(&mut s, sheet).unwrap();
    }
    let picture = only_picture(&answer);
    assert!((picture.grid.pitch - 25.4 / 1200.0).abs() < 1e-12 && picture.grid.pixels() <= WINDOW_PICTURE_PIXELS, "{:?}", picture.grid);
    let rect =
        |side: f64, tall: f64| Picture { source: 1, rect: Aabb2 { min: Vec2::new(0.0, 0.0), max: Vec2::new(side, tall) }, opacity: 1.0, clip: None };
    for (dpi, k) in [(2400.0, 2.0), (1200.0, 1.0), (25.0, 1.0)] {
        assert_eq!(window_grid(&rect(100.0, 20.0), dpi).unwrap().pitch, 25.4 / (dpi / k), "{dpi}");
    }
    assert!(window_grid(&rect(5000.0, 5000.0), 2400.0).unwrap().pixels() <= WINDOW_PICTURE_PIXELS, "the largest paper at the finest dpi fits");
}

/// A shaded view closed and opened again with nothing changed comes back whole: its lines up to date,
/// none drawn, and its picture's last pixels shown at once, the same rows, until it settles on the
/// same pixels.
#[test]
fn a_reopened_drawing_shows_its_kept_lines_and_pixels_at_once() {
    let (mut s, sheet, _) = shaded_front([200.0, 150.0]);
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let before = settled(&mut s, sheet);
    let last = only_picture(&before).rows.clone().unwrap();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "drawing.open", drawing);
    let reopened = extract(&mut s, sheet).unwrap();
    assert!(reopened.stale.is_empty(), "{:?}", reopened.stale);
    assert!(only_picture(&reopened).rows.as_ref().is_some_and(|rows| Arc::ptr_eq(rows, &last)), "the kept pixels show at once");
    let after = settled(&mut s, sheet);
    assert_eq!((bytes(&after.scene), s.drawing_scenes.projections), (bytes(&before.scene), 0));
    let picture = only_picture(&after);
    assert!(!picture.stale && **picture.rows.as_ref().unwrap() == *last, "{picture:?}");
}

/// Only the drawing closed last keeps its pictures' pixels: once another closes, the first keeps its
/// lines but no pixels, so what is kept stays within one drawing's pictures.
#[test]
fn only_the_drawing_closed_last_keeps_its_pictures_pixels() {
    let (mut s, sheet, id) = shaded_front([200.0, 150.0]);
    let first = s.drawing("test").unwrap().id;
    settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    let pixels = |s: &Session| s.drawing_scenes.kept.of(first).and_then(|kept| kept.views.get(&id)).map(|view| view.pixels.len());
    assert_eq!(pixels(&s), Some(1), "kept at its close");
    run(&mut s, "drawing.create", json!({"name": "Second"}));
    let second = s.drawing("test").unwrap().sheets[0].id;
    extract(&mut s, second).unwrap();
    run(&mut s, "drawing.close", json!({}));
    assert_eq!(pixels(&s), Some(0), "its lines are kept, its pixels aren't");
}

/// Places `bytes` on sheet `sheet` over `rect_mm` through `drawing.image.add`: the placement's id.
fn place_image(s: &mut Session, folder: &crate::tests::Folder, bytes: &[u8], sheet: u64, rect_mm: [f64; 4]) -> u64 {
    let file = folder.path("image.png");
    std::fs::write(&file, bytes).unwrap();
    let reply = run(s, "drawing.image.add", json!({"sheet": ids::encode(sheet), "file": file, "rect_mm": rect_mm}));
    ids::decode(reply["image"].as_str().unwrap()).unwrap()
}

/// Shows `bytes` in the legal owner's cell of every sheet's title block, the built-in block set on
/// sheet `sheet` first.
fn show_logo(s: &mut Session, folder: &crate::tests::Folder, bytes: &[u8], sheet: u64) {
    let block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    run(s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block}));
    let file = folder.path("logo.png");
    std::fs::write(&file, bytes).unwrap();
    run(s, "drawing.title_block.logo", json!({"cell": "legal_owner", "file": file}));
}

/// The page's picture `source` of a sheet's answer.
fn picture_of(answer: &SheetView, source: u64) -> &SheetPicture {
    answer.pictures.iter().find(|p| p.source == source).unwrap_or_else(|| panic!("no picture {source}: {:?}", brief(&answer.pictures)))
}

/// What each picture is, without its rows.
fn brief(pictures: &[SheetPicture]) -> Vec<String> {
    let one = |p: &SheetPicture| format!("{} {:?} rows {:?} stale {} why {:?}", p.source, p.grid, p.rows.as_ref().map(|r| r.len()), p.stale, p.why);
    pictures.iter().map(one).collect()
}

/// A whole PNG of two by two green pixels.
fn green_png() -> Vec<u8> {
    let pixels = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 160, 0, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// A placed image and a title block's logo are handed to the page as pixels, as a shaded view's
/// pictures are (#18413): waiting at first, then whole, on the grid the sheet's dpi gives each, and
/// the export's own rows on that grid, byte for byte. No bodies are read for them.
#[test]
fn a_placed_image_and_a_logo_hand_the_page_their_pixels() {
    use crate::drawing_pictures::tests::red_blue;
    let folder = crate::tests::Folder::new("page-image-pixels");
    let (mut s, sheet, _) = front_and_top();
    show_logo(&mut s, &folder, &red_blue(), sheet);
    let placed = place_image(&mut s, &folder, &red_blue(), sheet, [10.0, 20.0, 35.4, 32.7]);
    let first = extract(&mut s, sheet).unwrap();
    assert!(first.drawing_pictures && first.pictures.len() == 2, "{:?}", brief(&first.pictures));
    assert!(first.pictures.iter().all(|p| p.rows.is_none() && p.stale && p.why.is_none()), "{:?}", brief(&first.pictures));
    let done = settled(&mut s, sheet);
    assert!(!done.drawing_pictures && done.pictures.len() == 2, "{:?}", brief(&done.pictures));
    let d = s.drawing("test").unwrap().clone();
    let provider = crate::drawing_pictures::Provider::new(&d, sheet).unwrap();
    for picture in done.pictures.iter() {
        assert!(!picture.stale && picture.why.is_none() && picture.grid.pitch == 25.4 / DEFAULT_DPI, "{:?}", brief(std::slice::from_ref(picture)));
        let grid = picture.grid;
        let whole = GridWindow { x0: 0, y0: 0, x1: grid.width, y1: grid.height };
        let export = solidcraft_geom::paper::Pictures::rows(&provider, picture.source, &grid, whole).unwrap();
        assert!(**picture.rows.as_ref().unwrap() == export[..], "the page's pixels are the export's");
    }
    assert!(picture_of(&done, placed).grid.width >= 300, "{:?}", picture_of(&done, placed).grid);
    assert!(s.drawing_scenes.bodies.is_none(), "no bodies read for an image");
}

/// An image's pixels are made once: settled again, after a view moves and a sheet is added, they are
/// the same rows. A new dpi, rectangle or file makes them again, the last ones shown stale until then.
#[test]
fn a_sheet_images_pixels_are_made_once_until_its_file_rect_or_dpi_changes() {
    let folder = crate::tests::Folder::new("page-image-once");
    let (mut s, sheet, [front, _]) = front_and_top();
    let placed = place_image(&mut s, &folder, &crate::drawing_pictures::tests::red_blue(), sheet, [10.0, 20.0, 60.0, 45.0]);
    let rows_of = |answer: &SheetView| picture_of(answer, placed).rows.clone().unwrap();
    let first = rows_of(&settled(&mut s, sheet));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [160.0, 150.0]}}}));
    run(&mut s, "drawing.sheet.add", json!({}));
    let same = settled(&mut s, sheet);
    assert!(Arc::ptr_eq(&rows_of(&same), &first) && !picture_of(&same, placed).stale, "made once");

    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "dpi": DEFAULT_DPI / 2.0}));
    let answer = extract(&mut s, sheet).unwrap();
    let picture = picture_of(&answer, placed);
    assert!(answer.drawing_pictures && picture.stale && Arc::ptr_eq(picture.rows.as_ref().unwrap(), &first), "the last pixels, stale");
    let half = settled(&mut s, sheet);
    let at_half = rows_of(&half);
    assert!(!Arc::ptr_eq(&at_half, &first) && picture_of(&half, placed).grid.pitch == 25.4 / (DEFAULT_DPI / 2.0));

    let mut d = (**s.drawing("test").unwrap()).clone();
    let at = d.sheet_images.index_of(placed).unwrap();
    Arc::make_mut(&mut d.sheet_images[at]).rect_mm = [10.0, 20.0, 110.0, 70.0];
    s.doc_mut().put_drawing(Arc::new(d));
    let wider = settled(&mut s, sheet);
    assert!(!Arc::ptr_eq(&rows_of(&wider), &at_half) && picture_of(&wider, placed).grid.width > picture_of(&half, placed).grid.width);

    let other = place_image(&mut s, &folder, &green_png(), sheet, [200.0, 20.0, 220.0, 40.0]);
    let mut d = (**s.drawing("test").unwrap()).clone();
    let green = d.sheet_images.by_id(other).unwrap().image;
    let at = d.sheet_images.index_of(placed).unwrap();
    Arc::make_mut(&mut d.sheet_images[at]).image = green;
    d.drop_unused_images();
    s.doc_mut().put_drawing(Arc::new(d));
    let swapped = settled(&mut s, sheet);
    assert_eq!(rows_of(&swapped)[..4], [0, 160, 0, 255], "the new file's pixels");
}

/// The page's pixels of a sheet's images are capped together, before any file decodes: five 300 mm
/// squares at 300 dpi are 62.8 million pixels, each tried, so each says its file won't decode; the
/// sixth would make 75.4 million, over 67,108,864, so it says that instead.
#[test]
fn a_sheets_image_pixels_are_capped_together() {
    let folder = crate::tests::Folder::new("page-image-cap");
    let (mut s, sheet, _) = front_and_top();
    let header = crate::drawing_pictures::tests::png(2, 1);
    let mut placed: Vec<u64> =
        (0..6).map(|i| place_image(&mut s, &folder, &header, sheet, [f64::from(i), 0.0, 300.0 + f64::from(i), 300.0])).collect();
    placed.sort_unstable();
    let answer = settled(&mut s, sheet);
    let why = |id: u64| picture_of(&answer, id).why.clone().unwrap_or_default();
    for id in &placed[..5] {
        assert!(why(*id).contains("not a whole PNG or JPEG"), "{}", why(*id));
    }
    let capped = why(placed[5]);
    assert!(capped.contains("67108864") && capped.contains(&ids::encode(placed[5])), "{capped}");
    assert!(answer.pictures.iter().all(|p| p.rows.is_none()) && !answer.drawing_pictures);
}

/// An image refused its pixels keeps none from before either: once the sheet's files are over the
/// export's limit together, the pixels made for an image while they were under it are let go, so
/// what the page keeps never stands outside its limits.
#[test]
fn an_image_refused_its_pixels_keeps_none_from_before() {
    let folder = crate::tests::Folder::new("page-image-refused");
    let (mut s, sheet, _) = front_and_top();
    let first = place_image(&mut s, &folder, &crate::drawing_pictures::tests::red_blue(), sheet, [10.0, 20.0, 60.0, 45.0]);
    assert!(picture_of(&settled(&mut s, sheet), first).rows.is_some() && !s.drawing_scenes.images.is_empty());
    // Two more files whose headers take the sheet's files past the limit together.
    let more = [6000, 6001].map(|width| {
        let header = crate::drawing_pictures::tests::png(width, 6000);
        place_image(&mut s, &folder, &header, sheet, [100.0, 20.0, 150.0, 45.0])
    });
    let answer = settled(&mut s, sheet);
    for id in [first, more[0], more[1]] {
        let picture = picture_of(&answer, id);
        assert!(picture.rows.is_none() && picture.why.as_deref().is_some_and(|why| why.contains("pixels between them")), "{:?}", picture.why);
    }
    assert!(s.drawing_scenes.images.is_empty(), "the first image's pixels are let go");
}

/// A file that won't decode hands the page why, naming the placement, and isn't tried again.
#[test]
fn an_image_that_wont_decode_hands_the_page_why() {
    let folder = crate::tests::Folder::new("page-image-why");
    let (mut s, sheet, _) = front_and_top();
    let id = place_image(&mut s, &folder, &crate::drawing_pictures::tests::png(2, 1), sheet, [10.0, 20.0, 60.0, 45.0]);
    let answer = settled(&mut s, sheet);
    let picture = picture_of(&answer, id);
    let why = picture.why.clone().unwrap_or_default();
    assert!(
        picture.rows.is_none() && !picture.stale && why.contains(&ids::encode(id)) && why.contains("not a whole PNG or JPEG"),
        "{:?}",
        brief(std::slice::from_ref(picture))
    );
    assert!(!answer.drawing_pictures && !step(&mut s), "not tried again");
}

/// A logo's source is never a view picture's, even when the view's id is the small number a logo
/// would take: the page has both, each with its own pixels.
#[test]
fn a_logo_never_takes_a_views_picture_source() {
    let folder = crate::tests::Folder::new("page-logo-source");
    let (mut s, sheet, _) = shaded_front([200.0, 150.0]);
    let mut d = (**s.drawing("test").unwrap()).clone();
    d.views[0] = Arc::new(View { id: 1, ..(*d.views[0]).clone() });
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    show_logo(&mut s, &folder, &crate::drawing_pictures::tests::red_blue(), sheet);
    let answer = settled(&mut s, sheet);
    assert_eq!(answer.pictures.len(), 2, "{:?}", brief(&answer.pictures));
    assert!(answer.pictures.iter().all(|p| p.rows.is_some() && !p.stale), "{:?}", brief(&answer.pictures));
    let view = picture_of(&answer, 1);
    let logo = answer.pictures.iter().find(|p| p.source != 1).unwrap();
    assert!(view.grid != logo.grid, "{:?}", brief(&answer.pictures));
}

/// Drives the provider as the window does, with each job [`begin`] hands out run on another thread
/// and taken, and a [`step`] when it has none, until nothing waits: how many jobs had no view.
fn jobs_without_a_view(s: &mut Session) -> usize {
    let started = std::time::Instant::now();
    let mut count = 0;
    loop {
        if let Some(job) = begin(s) {
            count += usize::from(job.view().is_none());
            let done = std::thread::spawn(move || job.run()).join().unwrap();
            assert!(finish(s, done), "the job asked for last is taken");
        } else if !step(s) {
            return count;
        }
        assert!(started.elapsed().as_secs() < 120, "the sheet never settled");
    }
}

/// An image's decode is a job beside the window in its turn of the provider's work, after the views'
/// lines: [`begin`] hands it out once, a job of no view, and [`finish`] takes it; its rows are then
/// [`step`]'s. Once they are made, nothing is asked for.
#[test]
fn an_images_decode_is_a_job_beside_the_window() {
    let folder = crate::tests::Folder::new("page-image-job");
    let (mut s, sheet, _) = front_and_top();
    let placed = place_image(&mut s, &folder, &crate::drawing_pictures::tests::red_blue(), sheet, [10.0, 20.0, 60.0, 45.0]);
    extract(&mut s, sheet).unwrap();
    // The views are lines only, so the one job of no view is the image's decode.
    assert_eq!(jobs_without_a_view(&mut s), 1);
    let answer = extract(&mut s, sheet).unwrap();
    let picture = picture_of(&answer, placed);
    assert!(picture.rows.is_some() && !picture.stale && picture.why.is_none(), "{:?}", brief(std::slice::from_ref(picture)));
    assert!(!answer.drawing_pictures && begin(&mut s).is_none() && !step(&mut s), "nothing waits");
}

/// An image's decode asked for on one live drawing is taken into that drawing's pixels after another
/// drawing's page has been shown, as its views' jobs are, and the drawing open stays the other one.
#[test]
fn an_images_decode_finishes_in_its_own_drawings_cache() {
    let folder = crate::tests::Folder::new("page-image-two-drawings");
    let (mut s, [(first, first_sheet), (second, second_sheet)]) = two_live_drawing_pages();
    s.open_drawing = Some(first);
    let placed = place_image(&mut s, &folder, &crate::drawing_pictures::tests::red_blue(), first_sheet, [10.0, 20.0, 60.0, 45.0]);
    extract(&mut s, first_sheet).unwrap();
    let started = std::time::Instant::now();
    let decode = loop {
        match begin(&mut s) {
            Some(job) if job.view().is_none() => break job,
            Some(job) => assert!(finish(&mut s, job.run())),
            None => assert!(step(&mut s), "the image's decode is asked for before the sheet settles"),
        }
        assert!(started.elapsed().as_secs() < 120, "the sheet never settled");
    };
    let done = decode.run();
    s.open_drawing = Some(second);
    extract(&mut s, second_sheet).unwrap();
    assert!(finish(&mut s, done), "the other drawing's page keeps this request");
    assert_eq!(s.open_drawing, Some(second), "taking it leaves the drawing open as it was");
    s.open_drawing = Some(first);
    let answer = settled(&mut s, first_sheet);
    assert!(picture_of(&answer, placed).rows.is_some(), "{:?}", brief(&answer.pictures));
}

/// Shaded with its edges, a view draws its picture and over it the exact lines its line style
/// draws: visible edges for shaded with visible edges, and the dashed hidden ones too for shaded
/// with hidden edges. Shaded alone draws the picture and none of the model's lines.
#[test]
fn a_view_shaded_with_its_edges_draws_its_lines_over_its_picture() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let drawing = s.open_drawing.unwrap();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [30, 40, 5], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let mut drawn = |style: &str| {
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": style}}));
        let scene = settled(&mut s, sheet).scene;
        let ours = scene.groups.iter().find(|g| g.object == front).unwrap().items.clone();
        let pictures = ours.iter().filter(|item| matches!(item, Item::Picture(_))).count();
        let solid = ours.iter().filter(|item| matches!(item, Item::Stroke { pattern: None, .. })).count();
        let dashed = ours.iter().filter(|item| matches!(item, Item::Stroke { pattern: Some(_), .. })).count();
        let first = matches!(ours.first(), Some(Item::Picture(_)));
        (pictures, solid, dashed, first)
    };
    let (visible, hidden) = (drawn("visible"), drawn("visible_hidden"));
    assert!(visible.1 > 0 && visible.2 == 0 && hidden.2 > 0, "{visible:?} {hidden:?}");
    assert_eq!(drawn("shaded"), (1, 0, 0, true), "the picture only");
    assert_eq!(drawn("shaded_visible"), (1, visible.1, 0, true), "the picture, then the visible edges over it");
    assert_eq!(drawn("shaded_visible_hidden"), (1, hidden.1, hidden.2, true), "and the hidden edges");
}

/// A detail view of the block's front view (#4816): a circle of 10 mm round the front's top right
/// corner, (100, 20) on its plane, at twice the front's 1:2. Its lines are the corner's two edges,
/// cut to its window, a circle of 10 mm on paper round its centre; the front shows the region as a
/// thin circle of 5 mm round where it draws the corner, (175, 155), with the detail's letter, and the
/// detail's label reads DETAIL and its letter. The same in the file a sheet exports.
#[test]
fn a_detail_view_draws_its_region_cut_to_its_window_and_its_mark_on_the_parent() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let made = run(
        &mut s,
        "drawing.view.detail",
        json!({"parent": ids::encode(front), "boundary": {"circle": {"centre": [100.0, 20.0], "radius": 10.0}}, "place": {"at": [300.0, 100.0]}}),
    );
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    assert_eq!((made["scale"]["text"].as_str(), made["letter"].as_str()), (Some("1:1"), Some("A")), "{made}");
    let d = s.drawing("test").unwrap().clone();
    assert_eq!(d.label_text(detail, &|words| crate::paper_words::resolve(&d.language, words)).as_deref(), Some("DETAIL A\nSCALE 1:1"));
    let scene = built(&s, sheet);
    let status = scene.views.iter().find(|v| v.view == detail).map(|v| v.status.clone());
    assert_eq!(status, Some(Status::Drawn));
    // The detail's lines: inside its window, round (300, 100), the corner's two edges meeting there.
    let ours: Vec<&Item> = scene.scene.groups.iter().filter(|g| g.object == detail && g.kind == ObjectKind::View).flat_map(|g| &g.items).collect();
    let points: Vec<Vec2> = ours
        .iter()
        .flat_map(|item| match item {
            Item::Stroke { path, .. } => path.iter().flat_map(|seg| [seg.start(), seg.end()]).collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    assert!(!points.is_empty(), "the corner's edges are drawn");
    let centre = Vec2::new(300.0, 100.0);
    assert!(points.iter().all(|p| (*p - centre).len() <= 10.0 + 1e-6), "inside the window: {points:?}");
    assert!(points.iter().any(|p| (*p - centre).len() < 1e-6), "the corner sits on the detail's centre: {points:?}");
    // The mark on the parent: a closed thin circle of 5 mm round (175, 155).
    let mark =
        scene.scene.groups.iter().find(|g| {
            g.object == detail && g.kind == ObjectKind::ViewLabel && g.items.iter().any(|i| matches!(i, Item::Stroke { closed: true, .. }))
        });
    let circle = mark.and_then(|g| {
        g.items.iter().find_map(|i| match i {
            Item::Stroke { path, closed: true, width_mm, .. } => Some((path.clone(), *width_mm)),
            _ => None,
        })
    });
    let (path, width_mm) = circle.expect("the outline on the parent");
    assert_eq!(width_mm, LineKind::Thin.width_mm(LineGroup::DEFAULT));
    for seg in &path {
        let Seg2::Arc { center, radius, .. } = seg else { panic!("a circle: {path:?}") };
        assert!((*center - Vec2::new(175.0, 155.0)).len() < 1e-9 && (radius - 5.0).abs() < 1e-9, "{seg:?}");
    }
    assert!(mark.is_some_and(|g| g.items.iter().any(|i| matches!(i, Item::Text(_)))), "with the letter");
}

/// A section view's cutting line is drawn on its parent (#26386): the line through its points, an arrow
/// at each end pointing the arrows' way, and its letter past each arrow, all on the parent's paper;
/// the section's own label reads its letter twice about a dash.
#[test]
fn a_section_view_draws_its_cutting_line_with_arrows_and_letter_on_its_parent() {
    let (mut s, sheet, [front, _]) = front_and_top();
    // A full cut up the front's middle at x 50, its arrows to the right (the side the section keeps).
    let made = run(
        &mut s,
        "drawing.view.section",
        json!({"parent": ids::encode(front), "line": {"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"}, "place": {"at": [300.0, 60.0]}}),
    );
    let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
    assert_eq!(made["letter"].as_str(), Some("A"), "{made}");
    let d = s.drawing("test").unwrap().clone();
    assert_eq!(d.label_text(section, &|words| crate::paper_words::resolve(&d.language, words)).as_deref(), Some("A-A"), "its scale is its sheet's");
    let scene = built(&s, sheet);
    // The cut on the parent: the front view at 1:2 centred at (150, 150) maps its plane's x 50 to paper
    // x 150, and y -10 and 70 to y 140 and 180.
    let cut = scene
        .scene
        .groups
        .iter()
        .find(|g| g.object == section && g.kind == ObjectKind::ViewLabel && g.items.iter().any(|i| matches!(i, Item::Fill { .. })))
        .expect("the cutting line on the parent");
    let (path, pattern) = chain_of(cut);
    assert_eq!(path.len(), 1, "one straight cut: {path:?}");
    let Seg2::Line { a, b } = path[0] else { panic!("a straight cut: {path:?}") };
    assert!((a - Vec2::new(150.0, 140.0)).len() < 1e-9 && (b - Vec2::new(150.0, 180.0)).len() < 1e-9, "{a:?} {b:?}");
    // A long-dash dotted line (#26788): its first long dash centred on the cut's middle.
    assert_eq!(pattern, &crate::drawing_view::chain_line(1, LineGroup::DEFAULT, 40.0));
    // A wide piece at each end, one long dash (24 narrow widths, 6 mm) along the line.
    let v = Vec2::new;
    assert_eq!(wide_pieces_of(cut), vec![vec![(v(150.0, 140.0), v(150.0, 146.0))], vec![(v(150.0, 174.0), v(150.0, 180.0))]]);
    // An arrow at each end: its base on the line's end, its tip 3 mm the arrows' way (+x on paper).
    let side = 3.0 * (std::f64::consts::PI / 18.0).det_tan();
    let fills: Vec<Vec<Vec2>> = cut
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Fill { region } => Some(region.outer.segs.iter().flat_map(|seg| [seg.start(), seg.end()]).collect()),
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 2, "an arrow at each end: {fills:?}");
    for (end, fill) in [(Vec2::new(150.0, 140.0), &fills[0]), (Vec2::new(150.0, 180.0), &fills[1])] {
        let tip = end + Vec2::new(3.0, 0.0);
        let near = |want: Vec2| fill.iter().any(|p| (*p - want).len() < 1e-9);
        assert!(near(tip) && near(end + Vec2::new(0.0, side)) && near(end - Vec2::new(0.0, side)), "the arrow at {end:?}: {fill:?}");
    }
    // Its letter past each arrow's tip, on the arrows' way: one run apiece, and the pair stands
    // exactly the cut's length apart, one letter at each end.
    let letters: Vec<_> = cut
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Text(text) => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(letters.len(), 2, "the letter at each arrow");
    assert!(letters.iter().all(|text| text.text == "A"), "each run reads the letter");
    let (a, b) = (letters[0].origin, letters[1].origin);
    assert!((b.x - a.x).abs() < 1e-9 && (b.y - a.y - 40.0).abs() < 1e-9, "the letters at the two ends: {a:?} {b:?}");
}

/// A detail or section moved to a sheet of its own keeps its mark on the parent (#26730): the
/// parent's sheet still draws the detail's outline and the section's cut, and the child's sheet
/// keeps its label text alone, as ISO 128 puts a mark on the parent wherever the child's label sits.
#[test]
fn a_moved_detail_and_section_keep_their_mark_on_the_parent() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let made = run(
        &mut s,
        "drawing.view.detail",
        json!({"parent": ids::encode(front), "boundary": {"circle": {"centre": [100.0, 20.0], "radius": 10.0}}, "place": {"at": [300.0, 100.0]}}),
    );
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let made = run(
        &mut s,
        "drawing.view.section",
        json!({"parent": ids::encode(front), "line": {"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"}, "place": {"at": [300.0, 60.0]}}),
    );
    let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
    let other = s.drawing("test").unwrap().sheets.iter().find(|x| x.id != sheet).unwrap().id;
    run(&mut s, "drawing.view.move_to_sheet", json!({"view": ids::encode(detail), "sheet": "Other", "break_alignment": true}));
    run(&mut s, "drawing.view.move_to_sheet", json!({"view": ids::encode(section), "sheet": "Other", "break_alignment": true}));
    // The parent's sheet keeps both marks: the detail's closed outline and the section's arrows.
    let scene = built(&s, sheet);
    let marks = |scene: &SheetScene, view: u64, filled: bool| {
        scene.scene.groups.iter().any(|g| {
            g.object == view
                && g.kind == ObjectKind::ViewLabel
                && g.items.iter().any(|i| match i {
                    Item::Stroke { closed: true, .. } => !filled,
                    Item::Fill { .. } => filled,
                    _ => false,
                })
        })
    };
    assert!(marks(&scene, detail, false), "the detail's mark stays on its parent's sheet");
    assert!(marks(&scene, section, true), "the section's cut stays on its parent's sheet");
    // The child's sheet keeps its label text and none of the marks: the parent isn't there to draw
    // them on, and the letters read the child's label.
    let on_other = built(&s, other);
    assert!(!marks(&on_other, detail, false), "the detail's mark is not on the child's sheet");
    assert!(!marks(&on_other, section, true), "the section's cut is not on the child's sheet");
    let lettered = |view: u64| on_other.scene.groups.iter().any(|g| g.object == view && g.items.iter().any(|i| matches!(i, Item::Text(_))));
    assert!(lettered(detail) && lettered(section), "each label text is on the child's sheet");
}

/// A section view's cutting line on its parent (#26788): the narrow chain line along its whole path,
/// as the open stroke as wide as a thin line, and its pattern.
fn chain_of(cut: &Group) -> (&Vec<Seg2>, &Dashes) {
    let thin = LineKind::Thin.width_mm(LineGroup::DEFAULT);
    cut.items
        .iter()
        .find_map(|i| match i {
            Item::Stroke { path, closed: false, width_mm, pattern: Some(pattern) } if *width_mm == thin => Some((path, pattern)),
            _ => None,
        })
        .expect("the cutting line, a chain line as wide as a thin line")
}

/// The wide pieces of a section view's cutting line (#26788), each as its segments' ends, rounded to
/// 1e-9 mm so they compare: solid strokes as wide as a visible edge.
fn wide_pieces_of(cut: &Group) -> Vec<Vec<(Vec2, Vec2)>> {
    let wide = LineKind::Visible.width_mm(LineGroup::DEFAULT);
    let round = |p: Vec2| Vec2::new((p.x * 1e9).round() / 1e9, (p.y * 1e9).round() / 1e9);
    cut.items
        .iter()
        .filter_map(|i| match i {
            Item::Stroke { path, closed: false, width_mm, pattern: None } if *width_mm == wide => {
                Some(path.iter().map(|seg| (round(seg.start()), round(seg.end()))).collect())
            }
            _ => None,
        })
        .collect()
}

/// An offset section's cutting line (#26788) is one chain line through all its points, wide at both
/// ends and at each turn. A turn's piece runs half a long dash (3 mm) along each of its segments; an
/// end's piece runs a long dash (6 mm), but no further than its segment's middle.
#[test]
fn an_offset_sections_cutting_line_is_a_chain_line_wide_at_its_ends_and_turns() {
    let (mut s, sheet, [front, _]) = front_and_top();
    // Up at x 30, across at y 10, up at x 70: on the front's paper (1:2 about (150, 150)) legs of
    // 10 mm at x 140 and 160 and a step of 20 mm at y 150.
    let line = json!({"kind": "offset", "points": [[30.0, -10.0], [30.0, 10.0], [70.0, 10.0], [70.0, 30.0]], "arrows": "right"});
    let made = run(&mut s, "drawing.view.section", json!({"parent": ids::encode(front), "line": line, "place": {"at": [300.0, 60.0]}}));
    let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let scene = built(&s, sheet);
    let cut = scene
        .scene
        .groups
        .iter()
        .find(|g| g.object == section && g.kind == ObjectKind::ViewLabel && g.items.iter().any(|i| matches!(i, Item::Fill { .. })))
        .expect("the cutting line on the parent");
    let (path, pattern) = chain_of(cut);
    let ends: Vec<(Vec2, Vec2)> = path.iter().map(|seg| (seg.start(), seg.end())).collect();
    let want = [(140.0, 140.0), (140.0, 150.0), (160.0, 150.0), (160.0, 160.0)].map(|(x, y)| Vec2::new(x, y));
    assert_eq!(ends.len(), 3, "one path through the four points: {ends:?}");
    for (k, (a, b)) in ends.iter().enumerate() {
        assert!((*a - want[k]).len() < 1e-9 && (*b - want[k + 1]).len() < 1e-9, "segment {k}: {a:?} {b:?}");
    }
    assert_eq!(pattern, &crate::drawing_view::chain_line(1, LineGroup::DEFAULT, 40.0), "one pattern along the whole path");
    let v = Vec2::new;
    assert_eq!(
        wide_pieces_of(cut),
        vec![
            vec![(v(140.0, 140.0), v(140.0, 145.0))],
            vec![(v(140.0, 147.0), v(140.0, 150.0)), (v(140.0, 150.0), v(143.0, 150.0))],
            vec![(v(157.0, 150.0), v(160.0, 150.0)), (v(160.0, 150.0), v(160.0, 153.0))],
            vec![(v(160.0, 155.0), v(160.0, 160.0))],
        ]
    );
}

/// A half section's cutting line carries an arrow and its letter at its first end only (#13046). Its
/// last part turns square away from the arrows, so it runs along their way: an arrow there would lie
/// on the line, and its letter on the section beyond.
#[test]
fn a_half_sections_cutting_line_has_its_arrow_and_letter_at_its_first_end_only() {
    let (mut s, sheet, [front, _]) = front_and_top();
    // Across at y 10 to x 50, then down to y -10, its arrows left (up): on the front's paper (1:2
    // about (150, 150)) from (120, 150) to (150, 150), then down to (150, 140).
    let line = json!({"kind": "half", "points": [[-10.0, 10.0], [50.0, 10.0], [50.0, -10.0]], "arrows": "left"});
    let made = run(&mut s, "drawing.view.section", json!({"parent": ids::encode(front), "line": line, "place": {"at": [300.0, 60.0]}}));
    let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let scene = built(&s, sheet);
    let cut = scene
        .scene
        .groups
        .iter()
        .find(|g| g.object == section && g.kind == ObjectKind::ViewLabel && g.items.iter().any(|i| matches!(i, Item::Fill { .. })))
        .expect("the cutting line on the parent");
    let fills: Vec<Vec<Vec2>> = cut
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Fill { region } => Some(region.outer.segs.iter().flat_map(|seg| [seg.start(), seg.end()]).collect()),
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 1, "one arrow: {fills:?}");
    let tip = Vec2::new(120.0, 153.0);
    assert!(fills[0].iter().any(|p| (*p - tip).len() < 1e-9), "at the first end, pointing up: {fills:?}");
    let letters = cut.items.iter().filter(|i| matches!(i, Item::Text(_))).count();
    assert_eq!(letters, 1, "the letter at that arrow alone");
}

/// A section whose letter is hidden still draws its cutting line on its parent (#32740): the same
/// chain line and an arrow at each end, with no letter past them, and no label of its own (it reads
/// nothing else). Where its letters would stand there is nothing to click or to break a line for (#32741).
/// Shown again, the cut is drawn as it was, letters and all.
#[test]
fn a_section_whose_letter_is_hidden_still_draws_its_cutting_line_and_arrows() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let made = run(
        &mut s,
        "drawing.view.section",
        json!({"parent": ids::encode(front), "line": {"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"}, "place": {"at": [300.0, 60.0]}}),
    );
    let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let cut_of = |scene: &SheetScene| {
        scene
            .scene
            .groups
            .iter()
            .find(|g| g.object == section && g.kind == ObjectKind::ViewLabel && g.items.iter().any(|i| matches!(i, Item::Fill { .. })))
            .cloned()
    };
    let first = built(&s, sheet);
    let lettered = cut_of(&first).expect("the cutting line on the parent");
    let boxes = |scene: &SheetScene| scene.cuts.iter().map(|cut| cut.letters_mm().len()).collect::<Vec<_>>();
    assert_eq!(boxes(&first), [2], "a letter past each arrow");
    let letter = |s: &mut Session, set: Value| run(s, "drawing.view.edit", json!({"view": ids::encode(section), "set": {"label": set}}));
    letter(&mut s, json!({"show_letter": false}));
    let scene = built(&s, sheet);
    let cut = cut_of(&scene).expect("the cutting line, its letter hidden");
    let (path, _) = chain_of(&cut);
    let ends: Vec<(Vec2, Vec2)> = path.iter().map(|seg| (seg.start(), seg.end())).collect();
    assert_eq!(ends, chain_of(&lettered).0.iter().map(|seg| (seg.start(), seg.end())).collect::<Vec<_>>(), "the same line");
    assert_eq!(cut.items.iter().filter(|i| matches!(i, Item::Fill { .. })).count(), 2, "an arrow at each end");
    assert!(!cut.items.iter().any(|i| matches!(i, Item::Text(_))), "no letter: {:?}", cut.items);
    assert_eq!(boxes(&scene), [0], "no letter, so no box where one would stand");
    let label = scene.views.iter().find(|v| v.view == section).and_then(|v| v.label.clone());
    assert_eq!(label, None, "it reads nothing, so it draws no label");
    letter(&mut s, json!({"show_letter": true}));
    assert_eq!(cut_of(&built(&s, sheet)), Some(lettered), "shown again, the letters come back as they were");
}

/// The section `line` of the front view of [`front_and_top`], placed at (300, 60): the session, the
/// sheet, the front view and the section.
fn front_cut(line: Value) -> (Session, u64, u64, u64) {
    let (mut s, sheet, [front, _]) = front_and_top();
    let made = run(&mut s, "drawing.view.section", json!({"parent": ids::encode(front), "line": line, "place": {"at": [300.0, 60.0]}}));
    (s, sheet, front, ids::decode(made["view"].as_str().unwrap()).unwrap())
}

fn near_all(got: &[Vec2], want: &[(f64, f64)]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(p, (x, y))| (*p - Vec2::new(*x, *y)).len() < 1e-9)
}

/// A section view's cutting line is listed with the map it is drawn through (#32740): its section,
/// its parent, its line on the parent's plane, and its points and arrow on the sheet where the
/// sheet draws them. A point taken to the sheet and back is where it was. The page's sheet lists
/// the same cut.
#[test]
fn a_section_views_cut_is_listed_with_the_map_it_is_drawn_through() {
    let (mut s, sheet, front, section) = front_cut(json!({"kind": "half", "points": [[-10.0, 10.0], [50.0, 10.0], [50.0, -10.0]], "arrows": "left"}));
    let scene = built(&s, sheet);
    let [cut] = scene.cuts.as_slice() else { panic!("one cut: {:?}", scene.cuts) };
    assert_eq!((cut.view, cut.parent), (section, front));
    // On the front's paper (1:2 about (150, 150)), as the half section above draws it.
    assert!(near_all(&cut.points_mm(), &[(120.0, 150.0), (150.0, 150.0), (150.0, 140.0)]), "{:?}", cut.points_mm());
    let arrows: Vec<Vec2> = cut.arrows_mm().into_iter().flat_map(|(base, tip)| [base, tip]).collect();
    assert!(near_all(&arrows, &[(120.0, 150.0), (120.0, 153.0)]), "one arrow, at the first end, pointing up: {arrows:?}");
    for p in cut.line.points() {
        assert!((cut.to_plane(cut.to_sheet(*p)) - *p).len() < 1e-9, "{p:?} there and back");
    }
    let shown = settled(&mut s, sheet);
    let [listed] = shown.cuts.as_ref() else { panic!("the page's sheet lists it too: {:?}", shown.cuts) };
    assert!(listed.view == section && near_all(&listed.points_mm(), &[(120.0, 150.0), (150.0, 150.0), (150.0, 140.0)]));
}

/// A click on a section's cutting line picks the section view, before the parent it is drawn on
/// (#32740); its arrow and its letter pick it too. Beside the line, inside the parent, the parent is
/// picked: the line has no box to take that click. `drawing.scene.hit` picks by the same rule.
#[test]
fn a_click_on_a_cutting_line_picks_its_section_view_before_its_parent() {
    let (mut s, sheet, front, section) = front_cut(json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"}));
    let scene = built(&s, sheet);
    let [cut] = scene.cuts.as_slice() else { panic!("one cut: {:?}", scene.cuts) };
    let (a, b) = (cut.points_mm()[0], cut.points_mm()[1]);
    let on_line = a.lerp(b, 0.25) + Vec2::new(0.3, 0.0);
    let pick = |p: Vec2| hit_sheet(&scene.objects, &scene.cuts, p, 0.5).map(|hit| (hit.object, hit.kind));
    assert_eq!(pick(on_line), Some((section, ObjectKind::View)), "on the line");
    let (base, tip) = cut.arrows_mm()[0];
    assert_eq!(pick(base.lerp(tip, 0.6)), Some((section, ObjectKind::View)), "on its arrow");
    let letters = cut.letters_mm();
    assert_eq!(letters.len(), cut.arrows_mm().len(), "a letter past each arrow");
    for letter in &letters {
        assert_eq!(pick(letter.center()), Some((section, ObjectKind::View)), "on its letter {letter:?}");
    }
    assert_eq!(pick(a.lerp(b, 0.25) + Vec2::new(3.0, 0.0)), Some((front, ObjectKind::View)), "beside it, inside the parent");
    assert_eq!(cut_at(&scene.cuts, Vec2::new(f64::NAN, 0.0), 0.5), None);
    let read = run(&mut s, "drawing.scene.hit", json!({"sheet": ids::encode(sheet), "point_mm": [on_line.x, on_line.y], "band_mm": 0.5}));
    assert_eq!(read["hit"]["object"], json!(ids::encode(section)), "{read}");
}

/// A note's text over a cutting line is on top of it (#32741), whether the note is the sheet's or the
/// parent view's: a click there finds the note, and beside it the section. A turned text covers what is
/// inside it, not the corners of the box round it.
#[test]
fn a_click_on_a_text_over_a_cutting_line_finds_the_text() {
    let (mut s, sheet, front, section) = front_cut(json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"}));
    // On the sheet the line runs up x 150 from 140 to 180; the view's centre is (150, 150).
    for (anchor, at) in [(json!({"sheet": ids::encode(sheet)}), [146.0, 172.0]), (json!({"view": ids::encode(front)}), [-4.0, 22.0])] {
        let note = run(&mut s, "drawing.note.add", json!({"anchor": anchor, "at": at, "content": "NOTE"}))["note"].clone();
        let note = ids::decode(note.as_str().unwrap()).unwrap();
        let shown = settled(&mut s, sheet);
        let drawn = shown.objects.iter().find(|one| one.object == note).unwrap().bounds_mm;
        let p = Vec2::new(150.0, drawn.center().y);
        assert!(drawn.contains(p), "{anchor}: the line crosses the note: {drawn:?}");
        let pick = |p: Vec2| hit_sheet(&shown.objects, &shown.cuts, p, 0.5).map(|hit| (hit.object, hit.kind));
        assert_eq!(pick(p), Some((note, ObjectKind::Note)), "{anchor}: on the note");
        assert_eq!(cut_at(&shown.cuts, p, 0.5), None, "{anchor}: the line has no press there");
        let below = Vec2::new(150.0, drawn.min.y - 2.0);
        assert_eq!(pick(below), Some((section, ObjectKind::View)), "{anchor}: on the line below the note");
        let mut turned = shown.cuts[0].clone();
        turned.over = Arc::from([[(150.0, 160.0), (155.0, 165.0), (150.0, 170.0), (145.0, 165.0)].map(|(x, y)| Vec2::new(x, y))]);
        assert!(turned.covered_at(Vec2::new(150.0, 165.0)) && !turned.covered_at(Vec2::new(146.0, 161.0)), "a turned text's own box");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// A 5 mm fillet weld's symbol (#33763) on `view`'s `edge`, placed so that the middle of its text is at `x` on
/// the sheet, with its own place `up` above the view's centre: its id, and the box round its text on the sheet.
fn weld_with_text_at_x(s: &mut Session, sheet: u64, view: u64, edge: [f64; 3], x: f64, up: f64) -> (u64, Aabb2) {
    let fillet = json!({"kind": "fillet", "size": {"kind": "leg", "mm": 5}, "length_mm": null, "intermittent": null, "contour": null});
    let weld = json!({"arrow_side": fillet, "other_side": null, "all_round": false, "field": false, "tail": null});
    let added = json!({"view": ids::encode(view), "controls": {"edge": edge}, "at": [0.0, up], "weld": weld});
    let added = run(s, "drawing.manual_weld.add", added)["weld"].clone();
    let weld = ids::decode(added.as_str().unwrap()).unwrap();
    let text = |shown: &SheetView| {
        let texts = group_of(&shown.scene, weld).items.iter().filter(|item| matches!(item, Item::Text(_)));
        texts.fold(Aabb2::EMPTY, |bounds, item| bounds.union(&item_bounds(item, &shown.scene.fonts)))
    };
    let by = x - text(&settled(s, sheet)).center().x;
    run(s, "drawing.manual_weld.edit", json!({"weld": added, "set": {"at": [by, up]}}));
    (weld, text(&settled(s, sheet)))
}

/// A weld symbol's text over a cutting line is on top of it, as a note's is: a click there finds the weld
/// symbol, as it did before a cutting line was found by its strokes, and further down the line the section.
#[test]
fn a_click_on_a_weld_symbols_text_over_a_cutting_line_finds_the_symbol() {
    let (mut s, sheet, front, section) = front_cut(json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"}));
    // On the sheet the line runs up x 150 from 140 to 180; the view's top edge is at y 155.
    let (weld, text) = weld_with_text_at_x(&mut s, sheet, front, [50.0, 0.0, 20.0], 150.0, 15.0);
    let p = Vec2::new(150.0, text.center().y);
    assert!(text.contains(p) && p.y > 156.0 && p.y < 179.0, "the line crosses the text: {text:?}");
    let shown = settled(&mut s, sheet);
    let pick = |p: Vec2| hit_sheet(&shown.objects, &shown.cuts, p, 0.5).map(|hit| (hit.object, hit.kind));
    assert_eq!(pick(p), Some((weld, ObjectKind::WeldAnnotation)), "on the text");
    assert_eq!(cut_at(&shown.cuts, p, 0.5), None, "the line has no press there");
    assert_eq!(pick(Vec2::new(150.0, 142.0)), Some((section, ObjectKind::View)), "on the line below the view");
}

/// A detail view's region is given on the sheet as well as on the parent's plane, and both make the
/// same view; what isn't a region and a detail of a detail are refused.
#[test]
fn a_detail_views_region_and_what_it_refuses() {
    let (mut s, _, [front, _]) = front_and_top();
    let on_plane = run(
        &mut s,
        "drawing.view.detail",
        json!({"parent": ids::encode(front), "boundary": {"rectangle": {"min": [80.0, 10.0], "max": [100.0, 20.0]}}}),
    );
    let on_sheet = run(
        &mut s,
        "drawing.view.detail",
        json!({"parent": ids::encode(front), "boundary_mm": {"rectangle": {"min": [165.0, 150.0], "max": [175.0, 155.0]}}}),
    );
    let d = s.drawing("test").unwrap().clone();
    let kind = |reply: &Value| d.view(ids::decode(reply["view"].as_str().unwrap()).unwrap()).unwrap().kind.clone();
    let (ViewKind::Detail { boundary: a, .. }, ViewKind::Detail { boundary: b, .. }) = (kind(&on_plane), kind(&on_sheet)) else { panic!("details") };
    let (ga, gb) = (a.geometry().unwrap().shape().bounds(), b.geometry().unwrap().shape().bounds());
    assert!((ga.min - gb.min).len() < 1e-9 && (ga.max - gb.max).len() < 1e-9, "{a:?} {b:?}");
    let first = ids::decode(on_plane["view"].as_str().unwrap()).unwrap();
    for (p, why) in [
        (json!({"parent": ids::encode(front)}), "`boundary` or `boundary_mm` is needed"),
        (json!({"parent": ids::encode(front), "boundary": {"circle": {"centre": [0, 0], "radius": 0}}}), "radius"),
        (
            json!({"parent": ids::encode(front), "boundary": {"circle": {"centre": [0, 0], "radius": 1}}, "boundary_mm": {"circle": {"centre": [0, 0], "radius": 1}}}),
            "not both",
        ),
        (
            json!({"parent": ids::encode(first), "boundary": {"circle": {"centre": [90, 15], "radius": 2}}}),
            "not supported yet: a view made from a detail view",
        ),
        (json!({"parent": ids::encode(front), "boundary": {"square": {}}}), "boundary"),
    ] {
        let message = s.execute("drawing.view.detail", &p).unwrap_err().to_string();
        assert!(message.contains(why), "{p}: {message}");
    }
}

/// The paper items view `view` draws in `scene`.
fn drawn_in(scene: &SheetScene, view: u64) -> Vec<&Item> {
    scene.scene.groups.iter().filter(|g| g.object == view && g.kind == ObjectKind::View).flat_map(|g| &g.items).collect()
}

/// Whether every segment of `path` lies within `radius` of `centre`, sampled along it.
fn within(path: &[Seg2], centre: Vec2, radius: f64) -> bool {
    path.iter().all(|seg| (0..=8).all(|i| (seg.point_at(f64::from(i) / 8.0) - centre).len() <= radius + 1e-6))
}

/// A detail of a section view (#30348) keeps the section's cut: a region in the middle of the cut
/// face draws the section's hatch lines and nothing else, each cut to the region, 12 mm round on
/// paper (a 3 mm circle on the sheet, at 1:2, drawn at 2:1).
#[test]
fn a_detail_of_a_section_view_keeps_its_hatching_cut_to_its_region() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let line = json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"});
    let made = run(&mut s, "drawing.view.section", json!({"parent": ids::encode(front), "line": line, "place": {"at": [300.0, 60.0]}}));
    let section = made["view"].clone();
    let boundary = json!({"circle": {"centre": [300.0, 60.0], "radius": 3.0}});
    let made =
        run(&mut s, "drawing.view.detail", json!({"parent": section, "boundary_mm": boundary, "scale": "2:1", "place": {"at": [300.0, 200.0]}}));
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    assert!(d.resolve_view(detail).unwrap().cut.is_some(), "it keeps its parent's cut");
    let scene = built(&s, sheet);
    let state = scene.views.iter().find(|v| v.view == detail).unwrap();
    assert_eq!(state.status, Status::Drawn, "{:?}", state.why);
    assert!(state.hatches.iter().any(|h| h.body == "Block" && !h.filled && h.strokes > 0), "{:?}", state.hatches);
    let items = drawn_in(&scene, detail);
    let strokes: Vec<&[Seg2]> =
        items.iter().filter_map(|item| if let Item::Stroke { path, .. } = item { Some(path.as_slice()) } else { None }).collect();
    assert!(strokes.len() > 2, "its hatch lines: {items:?}");
    let block = state.hatches.iter().find(|h| h.body == "Block").unwrap();
    assert_eq!(block.strokes, strokes.len(), "its count is the lines its region kept, not the section's");
    let thin = LineKind::Thin.width_mm(LineGroup::DEFAULT);
    assert!(items.iter().all(|item| matches!(item, Item::Stroke { width_mm, .. } if *width_mm == thin)), "only hatch lines inside the cut face");
    assert!(strokes.iter().all(|path| within(path, Vec2::new(300.0, 200.0), 12.0)), "cut to its region: {strokes:?}");
    assert!(strokes.iter().any(|path| !within(path, Vec2::new(300.0, 200.0), 11.0)), "reaching its edge: {strokes:?}");
}

/// A section flipped to look the other way (#32740) keeps its detail on the part it showed: the cut
/// face is still hatched in it, and a second flip gives back the same region and the same picture.
#[test]
fn a_flipped_section_keeps_what_its_detail_shows() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let line = |arrows: &str| json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": arrows});
    let made = run(&mut s, "drawing.view.section", json!({"parent": ids::encode(front), "line": line("right"), "place": {"at": [300.0, 60.0]}}));
    let section = made["view"].clone();
    let boundary = json!({"circle": {"centre": [303.0, 61.0], "radius": 3.0}});
    let made =
        run(&mut s, "drawing.view.detail", json!({"parent": section, "boundary_mm": boundary, "scale": "2:1", "place": {"at": [300.0, 200.0]}}));
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let shown = |s: &Session| {
        let scene = built(s, sheet);
        let state = scene.views.iter().find(|v| v.view == detail).unwrap();
        assert_eq!(state.status, Status::Drawn, "{:?}", state.why);
        let strokes: usize = state.hatches.iter().filter(|h| h.body == "Block").map(|h| h.strokes).sum();
        (s.drawing("test").unwrap().view(detail).unwrap().kind.clone(), strokes, format!("{:?}", drawn_in(&scene, detail)))
    };
    let first = shown(&s);
    assert!(first.1 > 2, "hatched: {}", first.2);
    let flipped = run(&mut s, "drawing.view.edit", json!({"view": section, "set": {"line": line("left")}}));
    assert!(flipped["followers"].as_array().unwrap().contains(&json!(ids::encode(detail))), "{flipped}");
    let other = shown(&s);
    assert!(other.1 > 2, "still hatched: {}", other.2);
    assert_ne!(other.0, first.0, "its region is on the other side of the section's plane");
    run(&mut s, "drawing.view.edit", json!({"view": section, "set": {"line": line("right")}}));
    assert_eq!(shown(&s), first, "flipped back");
}

/// A detail of a section through a plate too thin to hatch (#30348) paints the part of its cut
/// face inside the region: the 0.5 mm strip, filled, crosses the 10 mm circle on paper and is cut
/// to it rather than refused, as a fill crossing a clip's edge would be.
#[test]
fn a_detail_of_a_section_cuts_a_filled_face_to_its_region() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 0.5, "body_name": "Plate"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let front = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "front", "scale": "1:1", "position_mm": [150, 150]}));
    let line = json!({"kind": "full", "points": [[30.0, -50.0], [30.0, 50.0]], "arrows": "right"});
    let made = run(&mut s, "drawing.view.section", json!({"parent": front["view"], "line": line, "place": {"at": [250.0, 150.0]}}));
    let boundary = json!({"circle": {"centre": [250.0, 150.0], "radius": 5.0}});
    let made =
        run(&mut s, "drawing.view.detail", json!({"parent": made["view"], "boundary_mm": boundary, "scale": "2:1", "place": {"at": [250.0, 60.0]}}));
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let scene = built(&s, sheet);
    let state = scene.views.iter().find(|v| v.view == detail).unwrap();
    assert_eq!(state.status, Status::Drawn, "{:?}", state.why);
    assert!(state.hatches.iter().any(|h| h.body == "Plate" && h.filled), "{:?}", state.hatches);
    let items = drawn_in(&scene, detail);
    let fills: Vec<&Region2> = items.iter().filter_map(|item| if let Item::Fill { region } = item { Some(region) } else { None }).collect();
    assert!(!fills.is_empty(), "its painted face: {items:?}");
    let centre = Vec2::new(250.0, 60.0);
    assert!(fills.iter().all(|region| within(&region.outer.segs, centre, 10.0)), "cut to its region: {fills:?}");
    let xs: Vec<f64> = fills.iter().flat_map(|region| region.outer.segs.iter().map(|seg| seg.start().x)).collect();
    let across = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max) - xs.iter().copied().fold(f64::INFINITY, f64::min);
    assert!(across > 19.0, "across the whole region: {across}");
}

/// A section view cutting through a round flange with a central bore and a 6-hole bolt circle
/// passes multiple circular holes inside a circular outer boundary through `solidcore-ops` and
/// hatches cleanly without warning.
#[test]
fn a_section_through_a_round_flange_with_bore_and_bolt_circle_hatches() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 50.0, "height": 10.0, "body_name": "Flange"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 10.0], "diameter": 30.0, "name": "Bore"}));
    run(&mut s, "solid.hole", json!({"position": [35.0, 0.0, 10.0], "diameter": 8.0, "name": "BoltHole"}));
    run(
        &mut s,
        "solid.pattern.circular",
        json!({"features": ["BoltHole"], "axis": {"dir": [0, 0, 1], "origin": [0, 0, 0]}, "count": 6, "name": "BoltCircle"}),
    );
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let front = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "front", "scale": "1:1", "position_mm": [150, 200]}));
    let line = json!({"kind": "full", "points": [[-60.0, 5.0], [60.0, 5.0]], "arrows": "right"});
    let made = run(&mut s, "drawing.view.section", json!({"parent": front["view"], "line": line, "place": {"at": [150.0, 100.0]}}));
    let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let scene = built(&s, sheet);
    let state = scene.views.iter().find(|v| v.view == section).unwrap();
    assert_eq!(state.status, Status::Drawn, "{:?}", state.why);
    assert!(state.why.is_none(), "expected no hatch refusal warning, got {:?}", state.why);
    assert!(
        state.hatches.iter().any(|h| h.body == "Flange" && !h.filled && h.strokes > 0),
        "expected hatched flange section, got {:?}",
        state.hatches
    );
}

/// A detail of a shaded view draws (#25425). It takes the parent's shaded style with its lines;
/// its picture fills the window's box and carries the window as its own clip, a circle of 10 mm
/// round (300, 100) or the 10 mm square round (300, 220), so every writer cuts its pixels to the
/// region. Its lines and its mark on the parent still draw, and the sheet's reply, clips and all,
/// keeps to its own schema.
#[test]
fn a_shaded_detail_view_draws_its_picture_cut_to_its_region() {
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "shaded_visible"}}));
    let mut detail = |boundary: Value, at: [f64; 2]| {
        let made = run(&mut s, "drawing.view.detail", json!({"parent": ids::encode(front), "boundary": boundary, "place": {"at": at}}));
        ids::decode(made["view"].as_str().unwrap()).unwrap()
    };
    let round = detail(json!({"circle": {"centre": [100.0, 20.0], "radius": 10.0}}), [300.0, 100.0]);
    let square = detail(json!({"rectangle": {"min": [90.0, 10.0], "max": [100.0, 20.0]}}), [300.0, 220.0]);
    let scene = built(&s, sheet);
    let near = |a: Vec2, b: Vec2| (a - b).len() < 1e-9;
    let windows = [
        (round, Clip::Circle { center: Vec2::new(300.0, 100.0), radius: 10.0 }),
        (square, Clip::Rect { min: Vec2::new(295.0, 215.0), max: Vec2::new(305.0, 225.0) }),
    ];
    for (view, window) in windows {
        let status = scene.views.iter().find(|v| v.view == view).map(|v| v.status.clone());
        assert_eq!(status, Some(Status::Drawn), "{window:?}");
        let ours: Vec<&Item> = scene.scene.groups.iter().filter(|g| g.object == view && g.kind == ObjectKind::View).flat_map(|g| &g.items).collect();
        let pictures: Vec<&Picture> = ours.iter().filter_map(|item| if let Item::Picture(p) = item { Some(p) } else { None }).collect();
        assert!(!pictures.is_empty(), "its picture: {ours:?}");
        for picture in pictures {
            let same = match (picture.clip, window) {
                (Some(Clip::Circle { center, radius }), Clip::Circle { center: c, radius: r }) => near(center, c) && (radius - r).abs() < 1e-9,
                (Some(Clip::Rect { min, max }), Clip::Rect { min: a, max: b }) => near(min, a) && near(max, b),
                _ => false,
            };
            assert!(same, "cut to its window: {picture:?}");
            let bounds = window.bounds();
            assert!(near(picture.rect.min, bounds.min) && near(picture.rect.max, bounds.max), "over the window's box: {picture:?}");
        }
        assert!(ours.iter().any(|item| matches!(item, Item::Stroke { .. })), "its lines over the picture");
        let mark =
            scene.scene.groups.iter().any(|g| {
                g.object == view && g.kind == ObjectKind::ViewLabel && g.items.iter().any(|i| matches!(i, Item::Stroke { closed: true, .. }))
            });
        assert!(mark, "its mark on the parent");
    }
    // With its border (#25423), the round one draws its window's thin outline, 10 mm round (300, 100),
    // over its picture: none before, one after.
    let outlines = |s: &Session| {
        let scene = built(s, sheet);
        let ours: Vec<Item> =
            scene.scene.groups.iter().filter(|g| g.object == round && g.kind == ObjectKind::View).flat_map(|g| g.items.clone()).collect();
        let picture = ours.iter().position(|item| matches!(item, Item::Picture(_)));
        let thin = LineKind::Thin.width_mm(LineGroup::DEFAULT);
        let on_window = |path: &[Seg2]| path.iter().all(|seg| ((seg.start() - Vec2::new(300.0, 100.0)).len() - 10.0).abs() < 1e-9);
        let at: Vec<usize> = ours
            .iter()
            .enumerate()
            .filter(|(_, item)| matches!(item, Item::Stroke { path, closed: true, width_mm, pattern: None } if *width_mm == thin && on_window(path)))
            .map(|(at, _)| at)
            .collect();
        assert!(at.iter().all(|at| picture.is_some_and(|p| p < *at)), "over its picture: {ours:?}");
        at.len()
    };
    assert_eq!(outlines(&s), 0, "no border yet");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(round), "set": {"border": true}}));
    assert_eq!(outlines(&s), 1, "its border");
    let reply = run(&mut s, CMD, json!({"sheet": "Sheet 1"}));
    assert!(reply["scene"].to_string().contains("\"clip\":"), "the reply has the pictures' clips");
    let schema = output_schema_for::<SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
}

/// A placed detail view's region and border change with `drawing.view.edit` (#25423). The front's
/// region (80, 10) to (100, 20) on its plane is (165, 150) to (175, 155) on the sheet, so `boundary`
/// and `boundary_mm` give the same region. Each edit is one undo step and names what it changed;
/// `drawing.view.inspect` reads both back; the detail draws from its new region and, with its border,
/// a thin closed outline round itself. A view that isn't a detail, and a region that isn't one, are
/// refused with nothing changed.
#[test]
fn a_detail_views_region_and_border_are_edited() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let made = run(
        &mut s,
        "drawing.view.detail",
        json!({"parent": ids::encode(front), "boundary": {"circle": {"centre": [100.0, 20.0], "radius": 10.0}}, "place": {"at": [300.0, 100.0]}}),
    );
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let kind = |s: &Session| s.drawing("test").unwrap().view(detail).unwrap().kind.clone();
    let edit = |s: &mut Session, set: Value| run(s, "drawing.view.edit", json!({"view": ids::encode(detail), "set": set}));
    let on_plane = json!({"rectangle": {"min": [80.0, 10.0], "max": [100.0, 20.0]}});
    let reply = edit(&mut s, json!({"boundary": on_plane, "border": true}));
    assert_eq!(reply["changed"], json!(["boundary", "border"]), "{reply}");
    let rectangle = DetailBoundary::Rectangle { min: [80.0, 10.0], max: [100.0, 20.0] };
    assert_eq!(kind(&s), ViewKind::Detail { parent: front, boundary: rectangle, border: true });
    let inspected = run(&mut s, "drawing.view.inspect", json!({"view": ids::encode(detail)}));
    assert_eq!(inspected["boundary"], json!({"rectangle": {"min": [80.0, 10.0], "max": [100.0, 20.0]}}), "{inspected}");
    assert_eq!(inspected["border"], json!(true), "{inspected}");
    // Its border: a thin closed outline of its window, 20 by 10 mm at 1:1 round (300, 100).
    let scene = built(&s, sheet);
    let border =
        scene.scene.groups.iter().filter(|g| g.object == detail && g.kind == ObjectKind::View).flat_map(|g| &g.items).find_map(|item| match item {
            Item::Stroke { path, closed: true, width_mm, .. } => Some((path.clone(), *width_mm)),
            _ => None,
        });
    let (path, width_mm) = border.expect("its border");
    assert_eq!(width_mm, LineKind::Thin.width_mm(LineGroup::DEFAULT));
    let ends: Vec<Vec2> = path.iter().map(|seg| seg.start()).collect();
    let corners = [Vec2::new(290.0, 95.0), Vec2::new(310.0, 95.0), Vec2::new(310.0, 105.0), Vec2::new(290.0, 105.0)];
    assert!(corners.iter().all(|c| ends.iter().any(|e| (*e - *c).len() < 1e-9)), "{ends:?}");
    // One undo step puts the circle back with no border; the region on the sheet makes the same edit.
    run(&mut s, "edit.undo", json!({}));
    let circle = DetailBoundary::Circle { centre: [100.0, 20.0], radius: 10.0 };
    assert_eq!(kind(&s), ViewKind::Detail { parent: front, boundary: circle, border: false });
    let reply = edit(&mut s, json!({"boundary_mm": {"rectangle": {"min": [165.0, 150.0], "max": [175.0, 155.0]}}}));
    assert_eq!(reply["changed"], json!(["boundary"]), "{reply}");
    let ViewKind::Detail { boundary: DetailBoundary::Rectangle { min, max }, .. } = kind(&s) else { panic!("a rectangle") };
    assert!([min[0] - 80.0, min[1] - 10.0, max[0] - 100.0, max[1] - 20.0].iter().all(|d| d.abs() < 1e-9), "{min:?} {max:?}");
    // Refused, nothing changed.
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for (view, set, why) in [
        (top, json!({"border": true}), "only a detail view"),
        (top, json!({"boundary": {"circle": {"centre": [0, 0], "radius": 1}}}), "only a detail view"),
        (detail, json!({"boundary": {"circle": {"centre": [0, 0], "radius": 0}}}), "radius"),
        // A region too small for the sheet to draw at the detail's scale: its outline would vanish.
        (detail, json!({"boundary": {"circle": {"centre": [100, 20], "radius": 1e-4}}}), "0.01 mm across"),
        (
            detail,
            json!({"boundary": {"circle": {"centre": [0, 0], "radius": 1}}, "boundary_mm": {"circle": {"centre": [0, 0], "radius": 1}}}),
            "not both",
        ),
        (detail, json!({"boundary": {"circle": {"centre": [1e300, 0], "radius": 1}}}), "boundary"),
    ] {
        let why_not = s.execute("drawing.view.edit", &json!({"view": ids::encode(view), "set": set})).unwrap_err().to_string();
        assert!(why_not.contains(why), "{set}: {why_not}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A detail's outline on its parent is a sheet object of the detail's (#25423), its boundary the
/// outline's box, (170, 150) to (180, 160) round the circle of 5 mm at (175, 155): a click on it picks
/// the detail, not the parent round it, and the handles that reshape it sit on that box.
#[test]
fn a_detail_views_outline_on_its_parent_picks_the_detail() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let made = run(
        &mut s,
        "drawing.view.detail",
        json!({"parent": ids::encode(front), "boundary": {"circle": {"centre": [100.0, 20.0], "radius": 10.0}}, "place": {"at": [300.0, 100.0]}}),
    );
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let scene = built(&s, sheet);
    let outline = scene.objects.iter().find(|o| o.object == detail && o.kind == ObjectKind::ViewLabel && o.boundary_mm.is_some());
    let b = outline.and_then(|o| o.boundary_mm).expect("the outline's object");
    assert!((b.min - Vec2::new(170.0, 150.0)).len() < 1e-9 && (b.max - Vec2::new(180.0, 160.0)).len() < 1e-9, "{b:?}");
    let picked = hit(&scene.objects, Vec2::new(179.0, 155.0), 0.5).map(|hit| (hit.object, hit.kind));
    assert_eq!(picked, Some((detail, ObjectKind::ViewLabel)));
}

/// One part with two bodies (#22107), the way woodwork makes a cabinet's boards: Carcass, 100 x 50 x
/// 20 mm along X, Y and Z from the origin, and Door, a 20 mm cube from (200, 0, 0), a body of its own.
pub(crate) fn carcass_and_door() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Carcass"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [200, 0, 0], "body_name": "Door", "operation": "new"}));
    s
}

/// A view's `hide_bodies` leaves out one body of a part (#22107): from the front at 1:1 both bodies'
/// outlines are 320 mm of line across 220 mm; with the door hidden, the carcass's 240 mm across 100,
/// its middle on the view's centre. The provider redraws the view as for any other setting.
#[test]
fn a_view_leaves_out_a_hidden_body_of_a_part() {
    let mut s = carcass_and_door();
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let made = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "scale": "1:1", "position_mm": [200, 150]}));
    let view = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let across = |scene: &Scene| {
        let group = scene.groups.iter().find(|g| g.object == view && g.kind == ObjectKind::View).unwrap();
        let (lo, hi, length) = reach(group);
        (lo.x, hi.x, length)
    };
    let (lo, hi, length) = across(&settled(&mut s, sheet).scene);
    assert!((hi - lo - 220.0).abs() < 1e-6 && (length - 320.0).abs() < 1e-6, "{lo} {hi} {length}");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"hide_bodies": [{"body": "Door"}]}}));
    let one = settled(&mut s, sheet);
    let (lo, hi, length) = across(&one.scene);
    assert!((lo - 150.0).abs() < 1e-6 && (hi - 250.0).abs() < 1e-6 && (length - 240.0).abs() < 1e-6, "{lo} {hi} {length}");
    assert_eq!(bytes(&one.scene), bytes(&built(&s, sheet).scene));
}

/// A view that shows only what the design shows (#22107) follows the browser's eyes through the
/// provider's cache, as the window reads it: hiding the door leaves that one view of four out of date
/// (the other three draw every body), and once drawn it is the carcass alone; showing the door again
/// puts it out of date again and brings the door back. A change that moves the revision alone (here
/// as a selection does) keeps the set the view was drawn from, so the view stays up to date.
#[test]
fn only_a_view_that_shows_the_design_follows_an_eye_toggle() {
    let mut s = carcass_and_door();
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let base = |s: &mut Session, at: [f64; 2], shows: &str| {
        let made = run(s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "scale": "1:2", "position_mm": at, "shows": shows}));
        ids::decode(made["view"].as_str().unwrap()).unwrap()
    };
    let design = base(&mut s, [100.0, 200.0], "design");
    let others = [base(&mut s, [300.0, 200.0], "all"), base(&mut s, [100.0, 80.0], "all"), base(&mut s, [300.0, 80.0], "all")];
    let across = |scene: &Scene, view: u64| {
        let group = scene.groups.iter().find(|g| g.object == view && g.kind == ObjectKind::View).unwrap();
        let (lo, hi, _) = reach(group);
        hi.x - lo.x
    };
    let both = settled(&mut s, sheet);
    assert!(both.stale.is_empty());
    assert!((across(&both.scene, design) - 110.0).abs() < 1e-6, "220 mm at 1:2");

    run(&mut s, "browser.visibility", json!({"items": ["Door"], "visible": false}));
    assert_eq!(extract(&mut s, sheet).unwrap().stale, vec![design], "only the view that follows the design");
    let one = settled(&mut s, sheet);
    assert!((across(&one.scene, design) - 50.0).abs() < 1e-6, "the carcass alone");
    for other in others {
        assert!((across(&one.scene, other) - 110.0).abs() < 1e-6, "every body");
    }
    assert_eq!(bytes(&one.scene), bytes(&built(&s, sheet).scene));

    let drawn_from = s.design_hidden();
    s.refresh_display();
    assert!(Arc::ptr_eq(&drawn_from, &s.design_hidden()), "the same set, the same Arc");
    assert!(extract(&mut s, sheet).unwrap().stale.is_empty(), "a revision alone redraws nothing");

    run(&mut s, "browser.visibility", json!({"items": ["Door"], "visible": true}));
    assert_eq!(extract(&mut s, sheet).unwrap().stale, vec![design]);
    let again = settled(&mut s, sheet);
    assert!((across(&again.scene, design) - 110.0).abs() < 1e-6, "the door is back");
}

/// A drawing whose views all draw every body never works out what the design hides (#22107), however
/// much the browser hides: following the eyes costs a sheet of "all" views nothing.
#[test]
fn a_sheet_of_views_of_every_body_never_reads_the_eyes() {
    let mut s = carcass_and_door();
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "scale": "1:1", "position_mm": [200, 150]}));
    run(&mut s, "browser.visibility", json!({"items": ["Door"], "visible": false}));
    crate::occurrences::DESIGN_HIDDEN_BUILDS.with(|n| n.set(0));
    let scene = settled(&mut s, sheet);
    built(&s, sheet);
    assert_eq!(crate::occurrences::DESIGN_HIDDEN_BUILDS.with(std::cell::Cell::get), 0);
    let group = scene.scene.groups.iter().find(|g| g.kind == ObjectKind::View).unwrap();
    let (lo, hi, _) = reach(group);
    assert!((hi.x - lo.x - 220.0).abs() < 1e-6, "the eye counts for nothing");
}

/// What the design hides for a drawing follows the eyes of bodies, placements and folders, and never
/// an open sketch (#22107): a body a sketch being edited rolls off stays drawn, so a drawing doesn't
/// change while someone sketches. A hidden placement hides the bodies under it, by their path.
#[test]
fn what_the_design_hides_leaves_an_open_sketch_alone() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Kept"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new", "body_name": "Gone"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.remove", json!({"bodies": ["Gone"]}));
    run(&mut s, "browser.visibility", json!({"items": ["Kept"], "visible": false}));
    let before = s.design_hidden();
    assert!(before.hides(&[], "Kept") && !before.hides(&[], "Gone"));
    run(&mut s, "timeline.roll_to", json!({"feature": "Edited"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    assert!(s.body_removed_later("Gone") && !s.body_visible("Gone"), "the viewport leaves it out");
    let sketching = s.design_hidden();
    assert!(sketching.hides(&[], "Kept") && !sketching.hides(&[], "Gone"), "a drawing doesn't");
    assert_eq!(*sketching, *before);

    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let placed = s.doc.occurrences[0].id;
    run(&mut s, "browser.visibility", json!({"paths": [[placed]], "visible": false}));
    let hidden = s.design_hidden();
    assert!(hidden.hides(&[placed], "Plate") && !hidden.hides(&[], "Plate"), "by its placement's path");
}

/// A vertical bore and a cross bore. Front and top SVG must contain no two-point path
/// shorter than 1e-3 mm, and each view must still draw a straight edge longer than 5 mm. The
/// sheet border is outside the view groups, so it does not count.
#[test]
fn odd_angle_cross_bores_export_no_sub_micron_stroke() {
    let mut cases = Vec::new();
    for degrees in [0.0_f64, 15.0, 30.0, 45.0, 60.0, 77.0, 89.5, 89.999] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 32, "base": [20, 15, -1], "operation": "cut", "targets": ["Block"]}));
        let a = f64::to_radians(degrees);
        let (cos_a, sin_a) = (a.det_cos(), a.det_sin());
        let base = [20.0 - 40.0 * cos_a, 15.0 - 40.0 * sin_a, 10.0];
        run(
            &mut s,
            "solid.cylinder",
            json!({"diameter": 4, "height": 80, "axis": [cos_a, sin_a, 0.0], "base": base, "operation": "cut", "targets": ["Block"]}),
        );
        cases.push((format!("a={degrees}"), cross_bore_sheet_strokes(s)));
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 12, "height": 10, "base": [20, 15, 20], "operation": "join", "targets": ["Block"]}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 32, "base": [20, 15, -1], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 42, "base": [-1, 15, 8], "axis": "X", "operation": "cut", "targets": ["Block"]}));
    cases.push(("boss".to_string(), cross_bore_sheet_strokes(s)));

    let report = cases
        .iter()
        .map(|(label, (short, edges))| format!("{label}: {short} two-point paths shorter than 1e-3 mm; both views keep an edge over 5 mm: {edges}"))
        .collect::<Vec<_>>()
        .join("\n");
    let clean = cases.iter().all(|(_, (short, edges))| *short == 0 && *edges);
    assert!(
        clean,
        "a cross-drilled block's front and top SVG must have no two-point path shorter than 1e-3 mm, and each view must keep a straight edge longer than 5 mm:\n{report}"
    );
}

/// Front and top SVG of `design`: how many two-point paths in the whole export are shorter than
/// 1e-3 mm, and whether both view groups (not the sheet border) contain a straight run over 5 mm.
fn cross_bore_sheet_strokes(design: Session) -> (usize, bool) {
    let (mut s, sheet, views) = front_and_top_of(design);
    let export = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet), "format": "svg"}));
    let svg = export["svg"].as_str().unwrap();
    let mut short = 0;
    for piece in svg.split(" d=\"").skip(1) {
        let Some((d, _)) = piece.split_once('"') else { continue };
        if cross_bore_two_point_length(d).is_some_and(|len| len < 1e-3) {
            short += 1;
        }
    }
    let views_with_edge = views
        .into_iter()
        .filter(|view| {
            let marker = format!("<g data-object=\"{view}\" data-kind=\"view\">\n");
            let Some((_, rest)) = svg.split_once(&marker) else { return false };
            let Some((group, _)) = rest.split_once("</g>") else { return false };
            group.split(" d=\"").skip(1).any(|piece| piece.split_once('"').is_some_and(|(d, _)| cross_bore_straight_length(d) > 5.0))
        })
        .count();
    (short, views_with_edge == 2)
}

/// `M<x> <y>L<x> <y>` and nothing else: its length in paper mm. Digits, an optional minus and an
/// optional fraction, as the SVG writer emits them.
fn cross_bore_two_point_length(d: &str) -> Option<f64> {
    let rest = d.strip_prefix('M')?;
    let (x0, y0, rest) = cross_bore_xy(rest)?;
    let rest = rest.strip_prefix('L')?;
    let (x1, y1, rest) = cross_bore_xy(rest)?;
    rest.is_empty().then_some((x1 - x0).det_hypot(y1 - y0))
}

/// Length of the straight pieces of `d` (`L`, and `Z` back to the subpath start). An arc or curve
/// stops the measure; the sheet border and the block edges are straight.
fn cross_bore_straight_length(d: &str) -> f64 {
    let mut rest = d;
    let mut total = 0.0;
    let mut pen: Option<(f64, f64)> = None;
    let mut start: Option<(f64, f64)> = None;
    while let Some(cmd) = rest.chars().next() {
        match cmd {
            'M' | 'L' => {
                let Some((x, y, next)) = cross_bore_xy(&rest[cmd.len_utf8()..]) else { break };
                if cmd == 'L' {
                    if let Some((px, py)) = pen {
                        total += (x - px).det_hypot(y - py);
                    }
                } else {
                    start = Some((x, y));
                }
                pen = Some((x, y));
                rest = next;
            }
            'Z' | 'z' => {
                if let (Some((px, py)), Some((sx, sy))) = (pen, start) {
                    total += (sx - px).det_hypot(sy - py);
                }
                pen = start;
                rest = &rest[cmd.len_utf8()..];
            }
            _ => break,
        }
    }
    total
}

/// One SVG point: `<x> <y>`.
fn cross_bore_xy(s: &str) -> Option<(f64, f64, &str)> {
    let (x, s) = cross_bore_svg_number(s)?;
    let s = s.strip_prefix(' ')?;
    let (y, s) = cross_bore_svg_number(s)?;
    Some((x, y, s))
}

/// A number as the SVG writer emits it: an optional minus, digits, and an optional fraction.
fn cross_bore_svg_number(s: &str) -> Option<(f64, &str)> {
    let bytes = s.as_bytes();
    let mut i = usize::from(bytes.first() == Some(&b'-'));
    let whole = i;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i == whole {
        return None;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        let frac = i;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == frac {
            return None;
        }
    }
    s[..i].parse().ok().map(|n| (n, &s[i..]))
}

/// A plate 100 across (x), 20 thick (y) and 100 tall (z), with Ø6 holes through it at the given
/// (x, z) centres, drawn by a front view that looks along y at 1:2 with automatic marks on.
fn bolted(centres: &[[f64; 2]]) -> (Session, u64, u64) {
    let holes: Vec<[f64; 3]> = centres.iter().map(|[x, z]| [*x, *z, 3.0]).collect();
    bolted_sized(&holes)
}

/// [`bolted`], each hole `[x, z, radius]`.
fn bolted_sized(holes: &[[f64; 3]]) -> (Session, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 100, "body_name": "Plate"}));
    for (i, [x, z, r]) in holes.iter().enumerate() {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": r, "height": 22, "base": [x, -1, z], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": format!("Bolt{i}")}),
        );
    }
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    (s, sheet, front)
}

/// Four holes at (75, 50), (50, 75), (25, 50) and (50, 25) lie 25 from (50, 50) and 90 degrees
/// apart: a bolt circle of diameter 50 centred on (50, 50). The view is 1:2, so on paper it is a
/// circle of radius 25 * 0.5 = 12.5 about the middle of the four marks, drawn as two chain-dashed
/// half circles beside the four crosses.
#[test]
fn four_equal_holes_round_one_circle_get_marks_and_a_bolt_circle() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]]);
    let scene = settled(&mut s, sheet).scene;
    assert_eq!(bytes(&scene), bytes(&built(&s, sheet).scene));
    let groups = automatic_scene_groups(&scene, front);
    assert_eq!(groups.len(), 5, "four marks and one bolt circle");
    let (crosses, circles): (Vec<_>, Vec<_>) = groups.iter().partition(|g| {
        g.items
            .iter()
            .all(|i| matches!(i, Item::Stroke { path, .. } if matches!(path.first(), Some(solidcraft_kernel::api::record::Seg2::Line { .. }))))
    });
    assert_eq!((crosses.len(), circles.len()), (4, 1));
    let boxes: Vec<_> = crosses.iter().map(|g| reach(g)).collect();
    let middle = boxes.iter().fold(Vec2::ZERO, |sum, (lo, hi, _)| sum + (*lo + *hi) * 0.5) * 0.25;
    for item in &circles[0].items {
        let Item::Stroke { path, width_mm, pattern, .. } = item else { panic!("a stroke") };
        let Some(solidcraft_kernel::api::record::Seg2::Arc { center, radius, .. }) = path.first() else { panic!("an arc") };
        assert!((radius - 12.5).abs() < 1e-6 && center.dist(middle) < 1e-6, "{center:?} {radius}");
        let want = LineKind::Centre.width_mm(LineGroup::Mm0_5);
        assert_eq!(*width_mm, want);
        let Some(pattern) = pattern else { panic!("dashed bolt circle") };
        assert_eq!(pattern.lengths_mm, vec![24.0 * want, 3.0 * want, 0.5 * want, 3.0 * want]);
    }
    assert_eq!(circles[0].items.len(), 2);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"line_group": "0.7"}}));
    let wide = LineKind::Centre.width_mm(LineGroup::Mm0_7);
    for group in automatic_scene_groups(&settled(&mut s, sheet).scene, front) {
        for item in &group.items {
            let Item::Stroke { width_mm, pattern: Some(pattern), .. } = item else { panic!("a dashed stroke") };
            assert_eq!(*width_mm, wide);
            assert_eq!(pattern.lengths_mm, vec![24.0 * wide, 3.0 * wide, 0.5 * wide, 3.0 * wide]);
        }
    }
}

/// The view's automatic groups split into crosses (all straight strokes) and bolt circles (all
/// arcs): each cross's middle, and each circle's centre, radius and the sweep its pieces cover.
fn crosses_and_circles(scene: &Scene, view: u64) -> (Vec<Vec2>, Vec<(Vec2, f64, f64)>) {
    let (mut crosses, mut circles) = (Vec::new(), Vec::new());
    for group in automatic_scene_groups(scene, view) {
        let arcs: Vec<(Vec2, f64, f64)> = group
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, .. } => match path.first() {
                    Some(Seg2::Arc { center, radius, sweep, .. }) => Some((*center, *radius, sweep.abs())),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        match arcs.first() {
            Some((centre, radius, _)) => circles.push((*centre, *radius, arcs.iter().map(|a| a.2).sum())),
            None => {
                let (lo, hi, _) = reach(&group);
                crosses.push((lo + hi) * 0.5);
            }
        }
    }
    (crosses, circles)
}

/// The bolt circle belongs to the pattern, not to each mark: excluding one hole of four keeps
/// the circle (diameter 50 at 1:2, radius 12.5 on paper) and drops only that cross; excluding all
/// four drops the circle too, and including one again brings it back.
#[test]
fn excluding_one_hole_keeps_the_bolt_circle_and_excluding_all_drops_it() {
    let centres = [[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]];
    let (mut s, sheet, front) = bolted(&centres);
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": view, "edge": [78, 0, 50]}));
    let (crosses, circles) = crosses_and_circles(&settled(&mut s, sheet).scene, front);
    assert_eq!((crosses.len(), circles.len()), (3, 1), "{crosses:?} {circles:?}");
    assert!((circles[0].1 - 12.5).abs() < 1e-6);
    for [x, z] in &centres[1..] {
        run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": view, "edge": [x + 3.0, 0.0, *z]}));
    }
    assert!(automatic_scene_groups(&settled(&mut s, sheet).scene, front).is_empty());
    let inspected = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view}));
    assert_eq!(inspected["bolt_circles"][0]["marks"], 4, "the circle is read before exclusions: {inspected}");
    assert!((inspected["bolt_circles"][0]["diameter"].as_f64().unwrap() - 50.0).abs() < 1e-6);
    let reference = inspected["exclusions"][0]["reference"].clone();
    run(&mut s, "drawing.auto_center_mark.include", json!({"view": view, "reference": reference}));
    let (crosses, circles) = crosses_and_circles(&settled(&mut s, sheet).scene, front);
    assert_eq!((crosses.len(), circles.len()), (1, 1));
}

/// Two plates stacked along the view direction, the ring cut through both: each body's four
/// holes lie on the same circle, which is drawn once. Two plates side by side, each with its own
/// ring, draw two circles.
#[test]
fn stacked_plates_draw_one_bolt_circle_and_side_by_side_plates_two() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 100, "body_name": "Upper", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 100, "corner": [0, 20, 0], "body_name": "Lower", "operation": "new"}));
    for (i, [x, z]) in [[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]].iter().enumerate() {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 3, "height": 42, "base": [x, -1, z], "axis": "Y", "operation": "cut", "targets": ["Upper", "Lower"], "name": format!("Bolt{i}")}),
        );
    }
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    let (_, circles) = crosses_and_circles(&settled(&mut s, sheet).scene, front);
    assert_eq!(circles.len(), 1, "{circles:?}");
    assert!((circles[0].1 - 12.5).abs() < 1e-6);

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 100, "body_name": "Left", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 100, "corner": [150, 0, 0], "body_name": "Right", "operation": "new"}));
    for (body, dx) in [("Left", 0.0), ("Right", 150.0)] {
        for (i, [x, z]) in [[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]].iter().enumerate() {
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": 3, "height": 22, "base": [x + dx, -1.0, *z], "axis": "Y", "operation": "cut", "targets": [body], "name": format!("{body}{i}")}),
            );
        }
    }
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    let (crosses, circles) = crosses_and_circles(&settled(&mut s, sheet).scene, front);
    assert_eq!((crosses.len(), circles.len()), (8, 2), "{circles:?}");
    assert!((circles[0].0.dist(circles[1].0) - 75.0).abs() < 1e-6, "150 apart at 1:2");
}

/// A ring's circle comes from where its holes are, not their sizes: one Ø8 hole among three Ø6
/// keeps the circle, and eight holes alternating Ø6 and Ø8 round one circle draw it once.
#[test]
fn a_ring_of_mixed_hole_sizes_draws_one_bolt_circle() {
    let ring = |n: usize, r: f64, size: &dyn Fn(usize) -> f64| -> Vec<[f64; 3]> {
        (0..n)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                [50.0 + r * a.det_cos(), 50.0 + r * a.det_sin(), size(i)]
            })
            .collect()
    };
    for (holes, radius) in
        [(ring(4, 25.0, &|i| if i == 0 { 4.0 } else { 3.0 }), 12.5), (ring(8, 30.0, &|i| if i % 2 == 0 { 3.0 } else { 4.0 }), 15.0)]
    {
        let (mut s, sheet, front) = bolted_sized(&holes);
        let (crosses, circles) = crosses_and_circles(&settled(&mut s, sheet).scene, front);
        assert_eq!((crosses.len(), circles.len()), (holes.len(), 1), "{holes:?}");
        assert!((circles[0].1 - radius).abs() < 1e-6, "{circles:?}");
    }
}

/// A hole 0.01 off the circle (at x = 75.01) breaks the ring: four marks, no circle, and
/// inspect says why.
#[test]
fn a_hole_a_hundredth_off_the_circle_has_no_bolt_circle() {
    let (mut s, sheet, front) = bolted(&[[75.01, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]]);
    let (crosses, circles) = crosses_and_circles(&settled(&mut s, sheet).scene, front);
    assert_eq!((crosses.len(), circles.len()), (4, 0));
    let inspected = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": ids::encode(front)}));
    assert!(inspected.get("bolt_circles").is_none(), "{inspected}");
    assert_eq!(inspected["no_bolt_circle"][0]["holes"], 4);
    assert_eq!(inspected["no_bolt_circle"][0]["why"], solidcraft_doc::drawing::auto_marks::ON_NO_CIRCLE);
}

/// A view turned 30 degrees on its sheet turns its marks and its circle together: the circle
/// is still centred on the middle of the four crosses, radius 12.5.
#[test]
fn a_turned_view_keeps_its_bolt_circle_on_its_marks() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]]);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"rotation": 30.0}}));
    let (crosses, circles) = crosses_and_circles(&settled(&mut s, sheet).scene, front);
    assert_eq!((crosses.len(), circles.len()), (4, 1));
    let middle = crosses.iter().fold(Vec2::ZERO, |sum, c| sum + *c) * 0.25;
    assert!(circles[0].0.dist(middle) < 1e-6 && (circles[0].1 - 12.5).abs() < 1e-6, "{circles:?} {middle:?}");
    for c in &crosses {
        assert!((c.dist(middle) - 12.5).abs() < 1e-6, "each cross on the circle: {c:?}");
    }
}

/// Deleting one hole of four leaves three at 0, 90 and 180 degrees: not even, so no circle.
#[test]
fn deleting_a_hole_of_the_ring_drops_its_bolt_circle() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]]);
    run(&mut s, "timeline.delete", json!({"feature": "Bolt3"}));
    let (crosses, circles) = crosses_and_circles(&settled(&mut s, sheet).scene, front);
    assert_eq!((crosses.len(), circles.len()), (3, 0));
}

/// A detail view draws its centre marks and bolt circle cut to its window, not whole at the
/// detail's scale. The window x 65..85, z 40..60 holds the hole at (75, 50) and the part of the
/// circle (radius 25 about (50, 50)) whose sine is within 10 / 25 of zero: a sweep of
/// 2 * asin(0.4) radians. The other three holes are outside.
#[test]
fn a_detail_view_cuts_its_bolt_circle_and_marks_to_its_window() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]]);
    let region = json!({"rectangle": {"min": [65.0, 40.0], "max": [85.0, 60.0]}});
    let made = run(&mut s, "drawing.view.detail", json!({"parent": ids::encode(front), "boundary": region, "place": {"at": [300.0, 100.0]}}));
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(detail), "enabled": true}));
    let scene = settled(&mut s, sheet).scene;
    let (crosses, circles) = crosses_and_circles(&scene, detail);
    assert_eq!((crosses.len(), circles.len()), (1, 1), "{crosses:?} {circles:?}");
    assert!((circles[0].2 - 2.0 * 0.4f64.det_asin()).abs() < 1e-6, "{circles:?}");
    assert_eq!(bytes(&scene), bytes(&built(&s, sheet).scene));
}

/// A bolt circle's arcs take gaps at sheet obstacles as a centre line's strokes do, each piece
/// keeping the dash phase it had: a line across the top of a circle of radius 10 cuts the first
/// half circle in two and leaves the second whole.
#[test]
fn bolt_circle_gaps_keep_the_arcs_dash_phase() {
    use solidcraft_feature_drawing::drawing_centre_mark::{GapCutter, GapObstacles};
    let original = marks::bolt_circle_group(42, Vec2::ZERO, 10.0, LineGroup::DEFAULT, true);
    let obstacles = GapObstacles { lines: vec![(Vec2::new(0.0, 9.0), Vec2::new(0.0, 11.0))], boxes: Vec::new() };
    let cut = marks::cut_gaps(original.clone(), &mut GapCutter::new(&obstacles, 1.0)).unwrap();
    assert_eq!(cut.items.len(), 3, "{cut:?}");
    assert_eq!(cut.items[2], original.items[1]);
    let Item::Stroke { pattern: Some(first), .. } = &original.items[0] else { panic!("a patterned stroke") };
    let period: f64 = first.lengths_mm.iter().sum();
    let half = std::f64::consts::FRAC_PI_2;
    for item in &cut.items[..2] {
        let Item::Stroke { path, pattern: Some(piece), .. } = item else { panic!("a patterned piece") };
        let Some(Seg2::Arc { start, sweep, radius, .. }) = path.first() else { panic!("an arc piece") };
        assert!(*start + *sweep < half - 0.05 || *start > half + 0.05, "the gap at the top: {start} {sweep}");
        assert!((piece.phase_mm - (first.phase_mm + radius * start).rem_euclid(period)).abs() < 1e-9);
    }
}

/// Rows, scatters, uneven rings and fewer than three holes have no bolt circle; each hole keeps
/// its mark. Three holes on a row at x = 20, 50, 80; three that are not evenly round their
/// circle (at 0, 90 and 180 degrees about (50, 50) at radius 25) are 35.36, 35.36 and 50 apart.
#[test]
fn rows_and_uneven_rings_draw_marks_but_no_bolt_circle() {
    for (centres, marks) in [
        (vec![[20.0, 50.0], [50.0, 50.0], [80.0, 50.0]], 3),
        (vec![[75.0, 50.0], [50.0, 75.0], [25.0, 50.0]], 3),
        (vec![[30.0, 30.0], [70.0, 30.0]], 2),
    ] {
        let (mut s, sheet, front) = bolted(&centres);
        let scene = settled(&mut s, sheet).scene;
        let groups = automatic_scene_groups(&scene, front);
        assert_eq!(groups.len(), marks, "{centres:?}");
        assert!(groups.iter().all(|g| {
            g.items
                .iter()
                .all(|i| matches!(i, Item::Stroke { path, .. } if matches!(path.first(), Some(solidcraft_kernel::api::record::Seg2::Line { .. }))))
        }));
    }
}

/// Without the view's automatic marks, a bolt pattern has neither marks nor a circle; switching
/// them off again takes both away, and undo and redo bring the same bytes back.
#[test]
fn a_view_without_automatic_marks_draws_no_bolt_circle_and_undo_redo_restore_it() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]]);
    let view = ids::encode(front);
    let on = settled(&mut s, sheet).scene;
    assert_eq!(automatic_scene_groups(&on, front).len(), 5);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": false}));
    assert!(automatic_scene_groups(&settled(&mut s, sheet).scene, front).is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(bytes(&settled(&mut s, sheet).scene), bytes(&on));
    run(&mut s, "edit.redo", json!({}));
    assert!(automatic_scene_groups(&settled(&mut s, sheet).scene, front).is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(automatic_scene_groups(&settled(&mut s, sheet).scene, front).len(), 5);
}

/// A hole of radius 6 about (50, 50) with a keyway 4 wide (z 48 to 52) cut from its wall out to
/// x = 59 leaves a wall that covers 2 * pi - 2 * asin(2 / 6) = 5.60 radians, over pi + 0.1: still a
/// round hole, with one mark at its centre and none for the keyway's own straight edges.
#[test]
fn a_hole_with_a_keyway_gets_one_mark() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 100, "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 22, "base": [50, -1, 50], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": "Bore"}),
    );
    run(&mut s, "solid.box", json!({"corner": [50, -1, 48], "length": 9, "width": 22, "height": 4, "operation": "cut"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true}));
    let scene = settled(&mut s, sheet).scene;
    let groups = automatic_scene_groups(&scene, front);
    assert_eq!(groups.len(), 1, "{groups:?}");
    let (lo, hi, _) = reach(&groups[0]);
    // The cross is centred on the hole: its two strokes are the hole's diameter 12 * 0.5 plus
    // twice the 2 mm overshoot, 10, long.
    let (width, height) = (hi.x - lo.x, hi.y - lo.y);
    assert!((width - 10.0).abs() < 1e-6 && (height - 10.0).abs() < 1e-6, "{lo:?} {hi:?}");
    assert_eq!(bytes(&scene), bytes(&built(&s, sheet).scene));
}

/// Holes far from the origin and a hostile scale never panic: the sheet is drawn or its marks
/// fail with a reason.
#[test]
fn bolt_patterns_at_extreme_places_never_panic() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]]);
    for (scale, radius) in [("1:1000", Some(0.025)), ("1000:1", None), ("1:1", Some(25.0))] {
        let _ = s.execute("drawing.view.edit", &json!({"view": ids::encode(front), "set": {"scale": scale}}));
        let scene = built(&s, sheet).scene;
        if let Some(radius) = radius {
            let (_, circles) = crosses_and_circles(&scene, front);
            assert_eq!(circles.len(), 1, "{scale}");
            assert!((circles[0].1 - radius).abs() < radius * 1e-9, "{scale}: {circles:?}");
        }
    }
}

/// Over-sampled polyline runs (such as 720-segment torus silhouettes or collinear spline chords)
/// simplify to within `chord_mm` while keeping endpoints exact, non-line segments untouched, and
/// closed loops valid under `Scene::validate` (Part of #860).
#[test]
fn simplify_view_group_compacts_dense_polylines_within_chord() {
    use std::f64::consts::FRAC_PI_2;
    let r = 0.4;
    let n = 720usize;
    let arc_pts: Vec<Vec2> = (0..=n)
        .map(|i| {
            let a = FRAC_PI_2 * i as f64 / n as f64;
            Vec2::new(100.0 + r * a.det_cos(), 100.0 + r * a.det_sin())
        })
        .collect();
    let arc_path: Vec<Seg2> = arc_pts.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
    let collinear_path: Vec<Seg2> = (0..32).map(|i| Seg2::Line { a: Vec2::new(i as f64, 10.0), b: Vec2::new((i + 1) as f64, 10.0) }).collect();
    let group = Group {
        object: 42,
        kind: ObjectKind::View,
        items: vec![
            Item::Stroke { path: arc_path, closed: false, width_mm: 0.5, pattern: None },
            Item::Stroke { path: collinear_path, closed: false, width_mm: 0.5, pattern: None },
        ],
    };
    assert_eq!(group.records(), 1 + 2 + 720 + 32);
    let compact = simplify_view_group(&group, CHORD_MM);
    assert_eq!(compact.items.len(), 2);
    let Item::Stroke { path: ref compact_arc, .. } = compact.items[0] else { panic!("expected stroke") };
    let Item::Stroke { path: ref compact_col, .. } = compact.items[1] else { panic!("expected stroke") };
    assert!(compact_arc.len() <= 12, "quarter circle of r=0.4 mm should simplify sharply: got {}", compact_arc.len());
    assert_eq!(compact_arc.first().unwrap().start(), arc_pts[0]);
    assert_eq!(compact_arc.last().unwrap().end(), arc_pts[n]);
    for &p in &arc_pts {
        let d = compact_arc
            .iter()
            .map(|seg| match *seg {
                Seg2::Line { a, b } => polyline_thin::point_to_segment_dist([p.x, p.y], [a.x, a.y], [b.x, b.y]),
                _ => f64::INFINITY,
            })
            .fold(f64::INFINITY, f64::min);
        assert!(d <= CHORD_MM + 1e-12, "deviation {d} > {CHORD_MM}");
    }
    assert_eq!(compact_col.len(), 1);
    assert_eq!((compact_col[0].start(), compact_col[0].end()), (Vec2::new(0.0, 10.0), Vec2::new(32.0, 10.0)));
    Scene::new(Vec2::new(420.0, 297.0), vec![compact]).validate().unwrap();
}

/// A line that goes to a point and straight back (a tiny edge an assembly's view draws twice) keeps
/// its turn when it is shorter than the chord: without it, the line's ends are one point and the sheet
/// refuses the whole view as a "collapsed curve" (#33381).
#[test]
fn simplify_view_group_keeps_the_turn_of_a_line_shorter_than_the_chord() {
    let (a, b) = (Vec2::new(148.486, 110.567), Vec2::new(148.491, 110.566));
    assert!(a.dist(b) < CHORD_MM);
    let there_and_back = vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: a }];
    let stroke = Item::Stroke { path: there_and_back, closed: true, width_mm: 0.5, pattern: None };
    let group = Group { object: 42, kind: ObjectKind::View, items: vec![stroke] };
    let compact = simplify_view_group(&group, CHORD_MM);
    assert_eq!(compact, group);
    assert_eq!(Scene::new(Vec2::new(420.0, 297.0), vec![compact]).validate(), Ok(()));
}

/// Multi-view sheets whose combined views exceed `MAX_RECORDS` compact their drawn views'
/// over-sampled polylines to `chord_mm` so all views fit, while sheets already under
/// `MAX_RECORDS` are left byte-for-byte untouched (Part of #860).
#[test]
fn assemble_compacts_real_views_only_when_sheet_exceeds_record_limit() {
    let (s, sheet, _) = front_and_top();
    let d = s.drawing("test").unwrap().clone();
    let record = Sheet { title_block: None, ..(**d.sheets.iter().find(|x| x.id == sheet).unwrap()).clone() };
    let make_view = |id: u64, segs: usize| {
        let path: Vec<Seg2> =
            (0..segs).map(|i| Seg2::Line { a: Vec2::new(i as f64 * 1e-3, 0.0), b: Vec2::new((i + 1) as f64 * 1e-3, 0.0) }).collect();
        let group = Group { object: id, kind: ObjectKind::View, items: vec![Item::Stroke { path, closed: false, width_mm: 0.5, pattern: None }] };
        Drawn {
            uncut_bodies: None,
            group: Some(Arc::new(group)),
            status: Status::Drawn,
            stats: None,
            boundary: None,
            plane_box: None,
            unbroken: None,
            frame: None,
            middle: Vec2::ZERO,
            owners: None,
            why: None,
            tessellation_failure: None,
            hatches: Vec::new(),
            unhatched: Vec::new(),
            chord_mm: Some(CHORD_MM),
            fonts: Vec::new(),
            holes: Holes::default(),
            cuts_nothing: false,
        }
    };
    let centre = Vec2::new(150.0, 150.0);
    // Under MAX_RECORDS: untouched.
    let small = [make_view(1, 500), make_view(2, 500)];
    let (scene_small, states_small, ..) =
        assemble_for_test(&record, Projection::Third, &labels(&record), &[], &[], small.iter().enumerate().map(|(i, v)| (i as u64 + 1, centre, v)))
            .unwrap()
            .finish()
            .unwrap();
    assert_eq!(states_small.iter().map(|v| v.status.name()).collect::<Vec<_>>(), ["drawn", "drawn"]);
    let view_segs_small: usize = scene_small
        .groups
        .iter()
        .filter(|g| g.kind == ObjectKind::View)
        .flat_map(|g| &g.items)
        .map(|it| match it {
            Item::Stroke { path, .. } => path.len(),
            _ => 0,
        })
        .sum();
    assert_eq!(view_segs_small, 1000);

    // Over MAX_RECORDS (60k + 60k > 100k): both views compact to 1 segment each and draw cleanly.
    let big = [make_view(1, 60_000), make_view(2, 60_000)];
    let (scene_big, states_big, ..) =
        assemble_for_test(&record, Projection::Third, &labels(&record), &[], &[], big.iter().enumerate().map(|(i, v)| (i as u64 + 1, centre, v)))
            .unwrap()
            .finish()
            .unwrap();
    assert_eq!(states_big.iter().map(|v| v.status.name()).collect::<Vec<_>>(), ["drawn", "drawn"]);
    let view_segs_big: usize = scene_big
        .groups
        .iter()
        .filter(|g| g.kind == ObjectKind::View)
        .flat_map(|g| &g.items)
        .map(|it| match it {
            Item::Stroke { path, .. } => path.len(),
            _ => 0,
        })
        .sum();
    assert_eq!(view_segs_big, 2);
}

/// The holes of a flat pattern view's perforations never cost the sheet a view (#38911): drawn where the
/// sheet has room for them, and all left out, with their number, where it hasn't. The other view then keeps
/// its lines as they are, the flat view the rest of its own, and a smaller flat view under it still draws
/// its holes. A hole is 3 records, so beside 80,000 lines, 1,000 holes and the smaller view's 1,000 are
/// 86,000 records, under the 100,000 a sheet takes, and 10,000 holes are 110,000.
#[test]
fn a_flat_views_perforation_gives_way_to_the_sheets_other_views() {
    let (s, sheet, _) = front_and_top();
    let d = s.drawing("test").unwrap().clone();
    let record = Sheet { title_block: None, ..(**d.sheets.iter().find(|x| x.id == sheet).unwrap()).clone() };
    let view = |id: u64, items: Vec<Item>, holes: Holes| Drawn {
        uncut_bodies: None,
        group: Some(Arc::new(Group { object: id, kind: ObjectKind::View, items })),
        status: Status::Drawn,
        stats: None,
        boundary: None,
        plane_box: None,
        unbroken: None,
        frame: None,
        middle: Vec2::ZERO,
        owners: None,
        why: None,
        tessellation_failure: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        chord_mm: Some(CHORD_MM),
        fonts: Vec::new(),
        holes,
        cuts_nothing: false,
    };
    let stroke = |path, closed| Item::Stroke { path, closed, width_mm: 0.5, pattern: None };
    let line = |i: usize| Seg2::Line { a: Vec2::new(i as f64 * 1e-3, 0.0), b: Vec2::new((i + 1) as f64 * 1e-3, 0.0) };
    let at = |i: usize| Vec2::new((i % 100) as f64, (i / 100) as f64);
    let half = |i: usize, start: f64| Seg2::Arc { center: at(i), radius: 0.25, start, sweep: std::f64::consts::PI };
    let flat = |id: u64, count: usize| {
        let items = (0..count).map(|i| stroke(vec![half(i, 0.0), half(i, std::f64::consts::PI)], true)).collect();
        let circles = Some(Arc::new(Group { object: id, kind: ObjectKind::View, items }));
        view(id, vec![stroke(vec![line(0)], false)], Holes { count, circles })
    };
    let other = view(1, vec![stroke((0..80_000).map(line).collect(), false)], Holes::default());
    let (centre, under) = (Vec2::new(150.0, 150.0), Vec2::new(150.0, 100.0));
    let small = flat(3, 1_000);
    for (count, drawn) in [(1_000, true), (10_000, false)] {
        let large = flat(2, count);
        let views = [(1, centre, &other), (2, centre, &large), (3, under, &small)].into_iter();
        let (scene, states, ..) = assemble_for_test(&record, Projection::Third, &labels(&record), &[], &[], views).unwrap().finish().unwrap();
        assert_eq!(states.iter().map(|v| v.status.name()).collect::<Vec<_>>(), ["drawn"; 3], "{count} holes");
        let of = |id: u64| scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
        assert!(matches!(&of(1).items[..], [Item::Stroke { path, .. }] if path.len() == 80_000), "{count} holes");
        assert_eq!((of(2).items.len(), of(3).items.len()), (if drawn { 1 + count } else { 1 }, 1_001));
        assert_eq!((states[1].records, states[2].records), (Some(of(2).records()), Some(of(3).records())));
        assert!(states[0].left_out.is_none() && states[2].left_out.is_none());
        let said = states[1].left_out.as_ref().is_some_and(|omitted| omitted.reason().starts_with("10000 perforation holes are left out"));
        assert_eq!((states[1].left_out.is_some(), said), (!drawn, !drawn), "{:?}", states[1].left_out);
    }
}

fn set_scene_break(s: &mut Session, view: u64, definition: Option<solidcraft_doc::drawing::view::ViewBreaks>) {
    s.edit_drawing("test", |d| {
        let record = d.views.iter_mut().find(|record| record.id == view).unwrap();
        Arc::make_mut(record).breaks = definition;
        Ok(())
    })
    .unwrap();
}

fn scene_break(start: f64, end: f64) -> solidcraft_doc::drawing::view::ViewBreaks {
    solidcraft_doc::drawing::view::ViewBreaks {
        line_angle: -std::f64::consts::FRAC_PI_2,
        shortening_axis: [1.0, 0.0],
        bands: vec![solidcraft_geom::drawing_break::Band { start, end, gap_mm: 5.0 }],
    }
}

/// A 100 mm front view at 1:2 loses 40 model mm and retains a 5 paper mm gap:
/// 50 - 20 + 5 = 35 mm on the sheet. The independently projected top view stays 50 mm wide.
#[test]
fn a_saved_break_shortens_the_real_scene_and_svg_without_changing_other_views() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let before = built(&s, sheet);
    let top_before = before.scene.groups.iter().find(|group| group.object == top && group.kind == ObjectKind::View).unwrap().clone();
    set_scene_break(&mut s, front, Some(scene_break(30.0, 70.0)));
    let drawing = s.drawing("test").unwrap().clone();
    validate_broken_view(&s, &drawing, front).unwrap();
    let drawn = built(&s, sheet);
    assert!(drawn.views.iter().all(|view| view.status == Status::Drawn));
    let group = drawn.scene.groups.iter().find(|group| group.object == front && group.kind == ObjectKind::View).unwrap();
    let (low, high, _) = reach(group);
    assert!((low - Vec2::new(125.0, 145.0)).len() < 1e-8, "{low:?}");
    assert!((high - Vec2::new(160.0, 155.0)).len() < 1e-8, "{high:?}");
    assert_eq!(drawn.scene.groups.iter().find(|group| group.object == top && group.kind == ObjectKind::View).unwrap(), &top_before);
    let (written, _) = solidcraft_io::paper::paper_svg(&drawn.scene.prepare().unwrap(), &NoPictures, DEFAULT_DPI).unwrap();
    let answer = run(&mut s, "drawing.export", json!({"sheet": "Sheet 1", "format": "svg"}));
    assert_eq!(answer["svg"].as_str().unwrap(), String::from_utf8(written).unwrap());
    let shown = settled(&mut s, sheet);
    assert_eq!(bytes(&shown.scene), bytes(&drawn.scene));
    let left = line_at(&mut s, sheet, Vec2::new(135.0, 145.0), 0.1).unwrap().unwrap();
    let right = line_at(&mut s, sheet, Vec2::new(155.0, 145.0), 0.1).unwrap().unwrap();
    assert_eq!(left.source, right.source, "retained fragments keep their model edge identity");
    assert_eq!(left.body, right.body);
    // The gap ends are x = 125 + 30/2 and x = 140 + 5. At these endpoints the last
    // stroke painted is a decorative zigzag, but the rail's bottom model edge is present too.
    for x in [140.0, 145.0] {
        let endpoint = line_at(&mut s, sheet, Vec2::new(x, 145.0), 0.1).unwrap().unwrap();
        assert_eq!((endpoint.body, endpoint.source), (left.body.clone(), left.source));
    }
    assert!(line_at(&mut s, sheet, Vec2::new(142.5, 145.0), 0.1).unwrap().is_none());
}

#[test]
fn a_failed_saved_break_keeps_the_rebuilt_view_selectable_to_clear_it() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let view = ids::encode(front);
    let angle = -std::f64::consts::FRAC_PI_2;
    run(&mut s, "drawing.view.break", json!({"view":view,"angle_rad":angle,"breaks":[{"start":30,"end":70,"gap_mm":5}]}));
    assert_eq!(settled(&mut s, sheet).views.iter().find(|state| state.view == front).unwrap().status, Status::Drawn);

    // The rebuilt block spans x=40..60, wholly inside the saved band. At 1:2 its
    // unbroken 20 x 20 front projection spans 10 x 10 mm around (150, 150) on paper.
    let block = s.doc.features[0].id;
    in_the_model(&mut s, "timeline.edit", json!({"feature":block.to_string(),"set":{"corner":[40,0,0],"length":20}}));
    let failed = settled(&mut s, sheet);
    let state = failed.views.iter().find(|state| state.view == front).unwrap();
    assert!(matches!(&state.status, Status::Failed(why) if why.contains("remove the whole view")), "{:?}", state.status);
    assert!(!failed.scene.groups.iter().any(|g| g.object == front && g.kind == ObjectKind::View));
    let object = failed.objects.iter().find(|o| o.object == front).unwrap();
    let bounds = object.boundary_mm.unwrap();
    assert!((bounds.min - Vec2::new(145.0, 145.0)).len() < 1e-8 && (bounds.max - Vec2::new(155.0, 155.0)).len() < 1e-8, "{bounds:?}");
    let pick = run(&mut s, "drawing.scene.hit", json!({"sheet":ids::encode(sheet),"point_mm":[150,150],"band_mm":0}));
    assert_eq!(pick["hit"]["object"], view);
    run(&mut s, "drawing.view.break", json!({"view":pick["hit"]["object"],"angle_rad":angle,"breaks":[]}));
    let restored = settled(&mut s, sheet);
    assert_eq!(restored.views.iter().find(|state| state.view == front).unwrap().status, Status::Drawn);
    assert!(restored.scene.groups.iter().any(|g| g.object == front && g.kind == ObjectKind::View && !g.items.is_empty()));
}

#[test]
fn changing_and_clearing_breaks_invalidates_only_the_affected_view_cache() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let before = settled(&mut s, sheet);
    let projections = s.drawing_scenes.projections;
    set_scene_break(&mut s, front, Some(scene_break(30.0, 70.0)));
    let waiting = extract(&mut s, sheet).unwrap();
    assert!(waiting.stale.contains(&front) && !waiting.stale.contains(&top));
    let broken = settled(&mut s, sheet);
    assert_eq!(s.drawing_scenes.projections, projections + 1);
    assert_eq!(bytes(&broken.scene), bytes(&built(&s, sheet).scene));
    set_scene_break(&mut s, front, Some(scene_break(35.0, 65.0)));
    let changed = settled(&mut s, sheet);
    assert_eq!(s.drawing_scenes.projections, projections + 2);
    assert_ne!(bytes(&changed.scene), bytes(&broken.scene));
    set_scene_break(&mut s, front, None);
    let restored = settled(&mut s, sheet);
    assert_eq!(s.drawing_scenes.projections, projections + 3);
    assert_eq!(bytes(&restored.scene), bytes(&before.scene));
}

#[test]
fn a_retained_circle_and_a_circle_crossing_the_breaks_are_accepted_but_an_outside_band_is_refused() {
    let (mut s, _, [front, _]) = front_and_top();
    let mut candidate = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(candidate.views.iter_mut().find(|view| view.id == front).unwrap()).breaks = Some(scene_break(130.0, 170.0));
    let why = validate_broken_view(&s, &candidate, front).unwrap_err().to_string();
    assert!(why.contains("each break line must cross"), "{why}");
    with_the_model(&mut s, |s| {
        run(s, "solid.cylinder", json!({"diameter": 20, "height": 20, "base": [140, 0, 0], "operation": "new", "body_name": "Round"}));
    });
    let made = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [250, 150]}));
    let top = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let mut candidate = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(candidate.views.iter_mut().find(|view| view.id == top).unwrap()).breaks = Some(scene_break(30.0, 70.0));
    // The existing circle at x=140, radius 10 is wholly beyond the band [30,70].
    validate_broken_view(&s, &candidate, top).unwrap();
    // #29414: the circle runs from x=130 to x=150, so both lines of the band [135,145] cross it
    // twice. It is split there: the third of it between the lines goes, the rest keeps its radius,
    // and the part past the band moves 5 mm (10 mm removed, a 5 mm gap) towards the other.
    let crossing = scene_break(135.0, 145.0);
    Arc::make_mut(candidate.views.iter_mut().find(|view| view.id == top).unwrap()).breaks = Some(crossing.clone());
    validate_broken_view(&s, &candidate, top).unwrap();
    assert!(s.drawing("test").unwrap().view(top).unwrap().breaks.is_none());
    set_scene_break(&mut s, top, Some(crossing));
    let sheet = s.drawing("test").unwrap().view(top).unwrap().sheet;
    let drawn = settled(&mut s, sheet);
    assert_eq!(drawn.views.iter().find(|view| view.view == top).unwrap().status, Status::Drawn);
    let group = drawn.scene.groups.iter().find(|group| group.object == top && group.kind == ObjectKind::View).unwrap();
    let arcs: Vec<_> = group
        .items
        .iter()
        .flat_map(|item| match item {
            Item::Stroke { path, .. } => path.as_slice(),
            _ => &[],
        })
        .filter_map(|seg| match seg {
            Seg2::Arc { center, radius, sweep, .. } if (*radius - 10.0).abs() < 1e-8 => Some((*center, *sweep)),
            _ => None,
        })
        .collect();
    // The far side's centre is the near side's moved 5 mm back towards it.
    let moved = arcs.iter().map(|(center, _)| center.x).fold(f64::INFINITY, f64::min);
    assert!(arcs.iter().all(|(center, _)| (center.x - moved).abs() < 1e-8 || (center.x - (moved + 5.0)).abs() < 1e-8), "{arcs:?}");
    assert!(arcs.iter().any(|(center, _)| (center.x - (moved + 5.0)).abs() < 1e-8), "{arcs:?}");
    let swept: f64 = arcs.iter().map(|(_, sweep)| sweep.abs()).sum();
    assert!((swept - 4.0 * std::f64::consts::FRAC_PI_3).abs() < 1e-8, "{swept} of {arcs:?}");
}

/// #29414 as reported: a hole drilled at an angle near one end of a rail is an ellipse in the top
/// view. It no longer stops a break through the middle of the rail, which shortens the view.
#[test]
fn an_angled_hole_away_from_the_cut_no_longer_stops_a_break() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 20, "height": 10, "body_name": "Rail"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 30, "base": [160, 10, -8], "axis": [1, 0, 1], "operation": "cut", "targets": ["Rail"]}),
    );
    run(&mut s, "drawing.create", json!({}));
    let made = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [150, 150]}));
    let view = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().view(view).unwrap().sheet;
    let reply = run(
        &mut s,
        "drawing.view.break",
        json!({"view": made["view"], "angle_rad": -std::f64::consts::FRAC_PI_2, "breaks": [{"start": 60, "end": 120, "gap_mm": 5}]}),
    );
    assert!((reply["shortening_mm"].as_f64().unwrap() - 55.0).abs() < 1e-6, "{reply}");
    let drawn = settled(&mut s, sheet);
    assert_eq!(drawn.views.iter().find(|v| v.view == view).unwrap().status, Status::Drawn);
    let group = drawn.scene.groups.iter().find(|group| group.object == view && group.kind == ObjectKind::View).unwrap();
    let (low, high, _) = reach(group);
    assert!((high.x - low.x - 145.0).abs() < 1e-6, "{low:?} {high:?}");
}

/// #29414: an edge whose paper stroke is a curve other than a circular arc (here an oval plate's
/// outline, seen from above) no longer stops a break. Two vertical cuts through the oval's middle
/// cut its outline as they cut straight edges, with or without a cached view, and the view is drawn
/// shortened by what they remove less the gap.
#[test]
fn a_break_cuts_an_oval_outline_with_or_without_a_cached_view() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Oval"}));
    run(&mut s, "sketch.ellipse", json!({"center": [100, 0], "major": [200, 0], "minor_radius": 15}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Oval", "distance": 5, "body_name": "Plate"}));
    run(&mut s, "drawing.create", json!({}));
    let made = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [150, 150]}));
    let view = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().view(view).unwrap().sheet;
    let mut candidate = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(candidate.views.iter_mut().find(|v| v.id == view).unwrap()).breaks = Some(scene_break(60.0, 140.0));
    // Before the view is drawn: projected once for the check.
    validate_broken_view(&s, &candidate, view).unwrap();
    let unbroken = settled(&mut s, sheet);
    let group = unbroken.scene.groups.iter().find(|group| group.object == view && group.kind == ObjectKind::View).unwrap();
    let (low, high, _) = reach(group);
    assert!((high.x - low.x - 200.0).abs() < 1e-6, "{low:?} {high:?}");
    // Once drawn: from the cached projection.
    validate_broken_view(&s, &candidate, view).unwrap();
    let params = json!({"view": made["view"], "angle_rad": -std::f64::consts::FRAC_PI_2, "breaks": [{"start": 60, "end": 140, "gap_mm": 5}]});
    let reply = run(&mut s, "drawing.view.break", params);
    assert!((reply["shortening_mm"].as_f64().unwrap() - 75.0).abs() < 1e-6, "{reply}");
    let drawn = settled(&mut s, sheet);
    assert_eq!(drawn.views.iter().find(|v| v.view == view).unwrap().status, Status::Drawn);
    let group = drawn.scene.groups.iter().find(|group| group.object == view && group.kind == ObjectKind::View).unwrap();
    let (low, high, _) = reach(group);
    assert!((high.x - low.x - 125.0).abs() < 1e-6, "{low:?} {high:?}");
    // Each side of the cut keeps its outline as strokes of several pieces, not one per chord, and
    // the two zigzag marks span the oval where the lines cross it.
    let strokes: Vec<_> = group.items.iter().filter_map(|item| if let Item::Stroke { path, .. } = item { Some(path) } else { None }).collect();
    assert!(strokes.iter().any(|path| path.len() > 2), "{strokes:?}");
    assert_eq!(strokes.iter().filter(|path| path.len() == 12).count(), 2, "two zigzag marks");
}

#[test]
fn a_break_preserves_exact_round_holes_on_a_rail_and_removes_the_middle_hole() {
    let (mut s, sheet, [front, _]) = front_and_top();
    with_the_model(&mut s, |s| {
        for x in [15.0, 50.0, 85.0] {
            run(s, "solid.cylinder", json!({"radius": 3, "height": 52, "base": [x, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"]}));
        }
    });
    settled(&mut s, sheet);
    let left = line_at(&mut s, sheet, Vec2::new(134.0, 150.0), 0.1).unwrap().unwrap();
    let right = line_at(&mut s, sheet, Vec2::new(169.0, 150.0), 0.1).unwrap().unwrap();
    assert!(matches!(left.path.as_slice(), [Seg2::Arc { .. }]));
    assert!(matches!(right.path.as_slice(), [Seg2::Arc { .. }]));
    let mut candidate = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(candidate.views.iter_mut().find(|view| view.id == front).unwrap()).breaks = Some(scene_break(30.0, 70.0));
    // The warmed source projection must pass the same provenance check as a fresh build.
    validate_broken_view(&s, &candidate, front).unwrap();
    set_scene_break(&mut s, front, Some(scene_break(30.0, 70.0)));
    let drawn = settled(&mut s, sheet);
    assert!(drawn.views.iter().all(|view| view.status == Status::Drawn));
    assert_eq!(bytes(&drawn.scene), bytes(&built(&s, sheet).scene));
    let group = drawn.scene.groups.iter().find(|group| group.object == front && group.kind == ObjectKind::View).unwrap();
    let arcs: Vec<_> = group
        .items
        .iter()
        .flat_map(|item| match item {
            Item::Stroke { path, .. } => path.as_slice(),
            _ => &[],
        })
        .filter_map(|seg| match seg {
            Seg2::Arc { center, radius, .. } => Some((*center, *radius)),
            _ => None,
        })
        .collect();
    assert!(arcs.iter().any(|(center, _)| center.distance(Vec2::new(132.5, 150.0)) < 1e-8));
    assert!(arcs.iter().any(|(center, _)| center.distance(Vec2::new(152.5, 150.0)) < 1e-8));
    assert!(
        arcs.iter().all(|(center, radius)| { (*radius - 1.5).abs() < 1e-8 && (center.x - 132.5).abs().min((center.x - 152.5).abs()) < 1e-8 }),
        "the middle hole is removed and the remaining holes stay exact circles: {arcs:?}"
    );
    let moved_left = line_at(&mut s, sheet, Vec2::new(134.0, 150.0), 0.1).unwrap().unwrap();
    let moved_right = line_at(&mut s, sheet, Vec2::new(154.0, 150.0), 0.1).unwrap().unwrap();
    assert_eq!((moved_left.source, moved_left.body), (left.source, left.body));
    assert_eq!((moved_right.source, moved_right.body), (right.source, right.body));
    let (svg, _) = solidcraft_io::paper::paper_svg(&drawn.scene.prepare().unwrap(), &NoPictures, DEFAULT_DPI).unwrap();
    assert!(String::from_utf8(svg).unwrap().contains("A1.5 1.5"));
}

/// #29148: Break View on a side view of a plain cylinder (900 × 30 mm) or hollow tube succeeds,
/// draws break lines across the cylinder's silhouette, shortens the paper span, and keeps the full
/// 900 mm linear dimension.
#[test]
fn a_break_shortens_a_plain_cylinder_and_tube_and_keeps_full_length_dimension() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 900, "axis": "X", "body_name": "Shaft"}));
    run(&mut s, "drawing.create", json!({}));
    let made = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:5", "position_mm": [150, 150]}));
    let front = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().view(front).unwrap().sheet;
    let dim = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": made["view"], "kind": {"linear": {"a": {"centre": [0, 0, 15]}, "b": {"centre": [900, 0, 15]}, "direction": "horizontal"}}}),
    );
    assert_eq!(dim["text"], "900.00", "{dim}");
    assert!((dim["value"].as_f64().unwrap() - 900.0).abs() < 1e-6, "{dim}");

    // Validate before the scene cache is warmed, then warm the cache and save the real break.
    let break_params = json!({"view": made["view"], "angle_rad": -std::f64::consts::FRAC_PI_2, "breaks": [{"start": 200, "end": 700, "gap_mm": 5}]});
    let mut candidate = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(candidate.views.iter_mut().find(|v| v.id == front).unwrap()).breaks = Some(scene_break(200.0, 700.0));
    validate_broken_view(&s, &candidate, front).unwrap();

    let unbroken = settled(&mut s, sheet);
    assert_eq!(unbroken.views.iter().find(|v| v.view == front).unwrap().status, Status::Drawn);

    let broken_reply = run(&mut s, "drawing.view.break", break_params);
    assert_eq!(broken_reply["count"], 1);
    assert!((broken_reply["shortening_mm"].as_f64().unwrap() - 95.0).abs() < 1e-6, "{broken_reply}");
    let drawn = settled(&mut s, sheet);
    assert_eq!(drawn.views.iter().find(|v| v.view == front).unwrap().status, Status::Drawn);
    let group = drawn.scene.groups.iter().find(|g| g.object == front && g.kind == ObjectKind::View).unwrap();
    let (low, high, _) = reach(group);
    // Unbroken at 1:5 is 180 mm × 6 mm; removing 500 model mm (100 paper mm) with a 5 mm gap
    // leaves an 85 mm × 6 mm view.
    assert!(((high.x - low.x) - 85.0).abs() < 1e-6, "shortened width: {low:?}..{high:?}");
    assert!(((high.y - low.y) - 6.0).abs() < 1e-6, "cylinder diameter height: {low:?}..{high:?}");
    let inspected_dim = run(&mut s, "drawing.dimension.inspect", json!({"dimension": dim["dimension"]}));
    assert_eq!(inspected_dim["text"], "900.00", "{inspected_dim}");
    assert!((inspected_dim["value"].as_f64().unwrap() - 900.0).abs() < 1e-6, "{inspected_dim}");

    // Cutting a bore through the shaft (a hollow tube) still builds its broken side view.
    with_the_model(&mut s, |s| {
        run(s, "solid.cylinder", json!({"diameter": 20, "height": 902, "base": [-1, 0, 0], "axis": "X", "operation": "cut", "targets": ["Shaft"]}));
    });
    let tube_drawn = settled(&mut s, sheet);
    assert_eq!(tube_drawn.views.iter().find(|v| v.view == front).unwrap().status, Status::Drawn);

    // A vertical Z-axis cylinder broken horizontally works as well.
    let mut sv = Session::default();
    run(&mut sv, "solid.cylinder", json!({"diameter": 30, "height": 900, "body_name": "Pin"}));
    run(&mut sv, "drawing.create", json!({}));
    let mv = run(&mut sv, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:5", "position_mm": [150, 150]}));
    let vfront = ids::decode(mv["view"].as_str().unwrap()).unwrap();
    let vsheet = sv.drawing("test").unwrap().view(vfront).unwrap().sheet;
    run(
        &mut sv,
        "drawing.view.break",
        json!({"view": mv["view"], "angle_rad": 0.0, "shortening_axis": [0, 1], "breaks": [{"start": 200, "end": 700, "gap_mm": 5}]}),
    );
    let vdrawn = settled(&mut sv, vsheet);
    assert_eq!(vdrawn.views.iter().find(|v| v.view == vfront).unwrap().status, Status::Drawn);
    let vgroup = vdrawn.scene.groups.iter().find(|g| g.object == vfront && g.kind == ObjectKind::View).unwrap();
    let (vlow, vhigh, _) = reach(vgroup);
    assert!(((vhigh.x - vlow.x) - 6.0).abs() < 1e-6, "vertical pin width: {vlow:?}..{vhigh:?}");
    assert!(((vhigh.y - vlow.y) - 85.0).abs() < 1e-6, "vertical pin shortened height: {vlow:?}..{vhigh:?}");
}

#[test]
fn broken_rail_arc_strokes_keep_their_closed_flag_width_and_source_index() {
    let frame = ViewFrame::new(NamedView::Front.basis(), "1:2".parse().unwrap(), Vec2::new(50.0, 10.0), Vec2::ZERO).unwrap();
    let map = scene_break(30.0, 70.0).map(frame.scale()).unwrap();
    let corners = [Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(100.0, 20.0), Vec2::new(0.0, 20.0)];
    let mut items: Vec<_> = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| Item::Stroke { path: vec![frame.seg_to_paper(&Seg2::Line { a, b })], closed: false, width_mm: 0.5, pattern: None })
        .collect();
    for x in [15.0, 50.0, 85.0] {
        items.push(Item::Stroke {
            path: vec![frame.seg_to_paper(&Seg2::Arc { center: Vec2::new(x, 10.0), radius: 3.0, start: 0.0, sweep: std::f64::consts::TAU })],
            closed: true,
            width_mm: 0.35,
            pattern: None,
        });
    }
    let group = Group { object: 1, kind: ObjectKind::View, items };
    let owners: Vec<_> = (0..7).map(Some).collect();
    let (shortened, sources) = cut_to_breaks(&group, &owners, &frame, &map, LineGroup::DEFAULT.into(), CHORD_MM).unwrap();
    let arcs: Vec<_> = shortened
        .items
        .iter()
        .zip(&sources)
        .filter_map(|(item, owner)| match item {
            Item::Stroke { path, closed, width_mm, pattern: None } if matches!(path.as_slice(), [Seg2::Arc { .. }]) => {
                Some((*closed, *width_mm, *owner))
            }
            _ => None,
        })
        .collect();
    assert_eq!(arcs, [(true, 0.35, Some(4)), (true, 0.35, Some(6))]);
}

// Count materialized candidate leaders by compiling the same layout module with a scoped vec!.
// The probe can also compile the layout from main with only this test file copied over.
#[path = "."]
mod ordinate_layout_probe {
    use std::cell::Cell;

    thread_local! {
        pub(super) static LEADERS: Cell<usize> = const { Cell::new(0) };
    }

    macro_rules! vec {
        ($first:expr, $second:expr $(, $rest:expr)* $(,)?) => {{
            $crate::drawing_scene::tests::ordinate_layout_probe::LEADERS.with(|count| count.set(count.get() + 1));
            ::std::vec![$first, $second $(, $rest)*]
        }};
        ($($tokens:tt)*) => { ::std::vec![$($tokens)*] };
    }

    #[allow(dead_code)]
    #[allow(clippy::duplicate_mod, reason = "The regression overlays this test file on main and counts allocations in the layout source")]
    #[path = "drawing_dimension_paper.rs"]
    pub(super) mod paper;
}

/// An A3 sheet with a row of blocks almost touching its left edge. The spread numbers reach past
/// that edge on either side of the view, so the search tries shorter offsets and keeps its original
/// offset. In both the short and the long set only the final leaders need to be built.
#[test]
fn ordinate_search_builds_one_leader_per_member() {
    use ordinate_layout_probe::{LEADERS, paper};

    let mut s = Session::default();
    for i in 0..36 {
        run(
            &mut s,
            "solid.box",
            json!({"length": 2, "width": 6, "height": 8, "corner": [3 * i, 0, 0], "body_name": format!("Block {}", i + 1), "operation": "new"}),
        );
    }
    run(&mut s, "drawing.create", json!({"template": "iso-a3-part", "omit_first_sheet_title_block": true}));
    let placed = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [56, 120]}));
    let view = ids::decode(placed["view"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.scene", json!({"sheet": "Sheet 1"}));

    for target_count in [8, 35] {
        let targets: Vec<_> = (1..=target_count).map(|i| [3 * i, 0, 8]).collect();
        let added = run(
            &mut s,
            "drawing.dimension.add",
            json!({
                "view": ids::encode(view),
                "kind": {"ordinate": {"origin": [0, 0, 8], "targets": targets, "direction": "horizontal"}},
                "offset_mm": 90,
            }),
        );
        assert_eq!(added["status"], "ok");
        assert_eq!(added["members"].as_array().unwrap().len(), target_count);
        let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
        let d = s.drawing("test").unwrap();
        let dimension = d.dimension(id).unwrap();
        let resolved = s.doc.resolve_dimensions(&s.model, d, &[id]).unwrap();
        let on = crate::drawing_view::view_on_sheet(&s, d, view, true, "test").unwrap();
        let shape = view_shape_now(&s, d, view).unwrap();
        assert_eq!(shape.neighbours.len(), 4, "only the ISO sheet edges bound the view");
        let fonts = PaperFonts::new(&d.font, &d.language, true);
        let local = paper::ViewShape {
            boundary: shape.boundary,
            lines: shape.lines.as_deref(),
            neighbours: &shape.neighbours,
            centre_strokes: &shape.centre_strokes,
        };

        LEADERS.with(|count| count.set(0));
        let laid = paper::paper_group(
            dimension,
            &resolved[0],
            &on.frame,
            on.rotation,
            None,
            on.line_group,
            d.dimension_ends(dimension),
            paper::TextDirection::of(d),
            &fonts,
            local,
            crate::drawing_dimension_paper::text_height_mm(d, dimension),
        )
        .unwrap();
        let built = LEADERS.with(std::cell::Cell::get);
        assert_eq!(laid.layout.lines.len(), target_count + 1);
        assert_eq!(built, target_count + 1, "the paper-edge search rebuilt leaders for {target_count} targets");
    }
}

/// The original solid strokes are an optional edit cache, counted with the sheet's other stores.
/// Releasing that cache changes neither the rendered sheet nor the validity of the next edit.
#[test]
fn a_sheet_counts_and_releases_original_break_strokes_without_changing_its_scene() {
    let (mut s, sheet, [front, _]) = front_and_top();
    set_scene_break(&mut s, front, Some(scene_break(30.0, 70.0)));
    let before = bytes(&settled(&mut s, sheet).scene);
    let cache = &s.drawing_scenes;
    let source = cache.views[&front].drawn.break_source_bytes();
    assert!(source > std::mem::size_of::<Group>());
    let prepared = |s: &Session| KeptKind::ALL.map(|kind| s.drawing_scenes.prepared.as_ref().map_or(0, |p| p.kept_bytes(kind)));
    let held = prepared(&s);
    s.drawing_scenes.keep_within(held.iter().sum::<usize>() + source - 1);
    assert!(s.drawing_scenes.views[&front].drawn.unbroken.is_none());
    assert_eq!(prepared(&s), held, "optional break-edit strokes go before prepared work");
    let drawing = s.drawing("test").unwrap().clone();
    validate_broken_view(&s, &drawing, front).unwrap();
    assert_eq!(bytes(&settled(&mut s, sheet).scene), before);
    s.drawing_scenes.keep_within(0);
    assert_eq!(prepared(&s), [0; 4]);
    assert_eq!(bytes(&settled(&mut s, sheet).scene), before);
    set_scene_break(&mut s, front, Some(scene_break(35.0, 65.0)));
    let drawing = s.drawing("test").unwrap().clone();
    validate_broken_view(&s, &drawing, front).unwrap();
    assert_ne!(bytes(&settled(&mut s, sheet).scene), before);
}

/// A view's lines `finish` drops (#28854), cancelled or asked from a model that has changed since,
/// leave what their job prepared to the next view's job, which carries it to its own model state: a
/// body the change left as it was isn't prepared again. `finish_dropping` is the old code, which let
/// it go with the lines. The sheet ends the built one either way.
mod dropped_view_jobs {
    use super::*;

    /// The old `finish`: what a dropped view's job prepared goes with its lines.
    fn finish_dropping(s: &mut Session, mut done: Done) -> bool {
        if let Worked::View(view) = &mut done.0 {
            (view.prepared, view.section_prepared) = (None, None);
        }
        // The sheet holds them too since views share them (#43319).
        s.drawing_scenes.prepared = None;
        finish(s, done)
    }

    /// The views waiting, drawn beside the window; per view, the bodies it prepared and the scenes
    /// `hlr` drew for it.
    fn drain(s: &mut Session, sheet: u64) -> BTreeMap<u64, (usize, usize)> {
        while let Some(job) = begin(s) {
            assert!(finish(s, job.run()));
        }
        let shown = extract(s, sheet).unwrap();
        assert!(shown.stale.is_empty());
        assert_eq!(bytes(&shown.scene), bytes(&built(s, sheet).scene));
        shown.views.iter().filter_map(|view| view.stats.map(|stats| (view.view, (stats.prepared, stats.scenes)))).collect()
    }

    fn cube(s: &mut Session, name: &str, corner: [f64; 3]) {
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner, "body_name": name, "operation": "new"}));
    }

    #[test]
    fn the_next_view_takes_what_a_dropped_one_prepared() {
        for old in [false, true] {
            let finished = if old { finish_dropping } else { finish };
            let (mut s, sheet, [front, top]) = front_and_top();
            // The views are drawn in id order: the job dropped is the first's, the other is drawn
            // after it.
            let first = |s: &mut Session| {
                extract(s, sheet).unwrap();
                let job = begin(s).unwrap();
                let dropped = job.view().unwrap();
                (dropped, if dropped == front { top } else { front }, job.run())
            };
            // Cancelled: the model is the same, so the view prepares nothing again and has `hlr`
            // draw nothing again.
            let (dropped, other, cancelled) = first(&mut s);
            cancel(&mut s);
            assert!(!finished(&mut s, cancelled));
            let stats = drain(&mut s, sheet);
            assert_eq!((stats[&dropped], stats[&other]), if old { ((1, 1), (0, 1)) } else { ((0, 0), (0, 1)) });
            // Asked from a model that has changed since: only the body the change made is prepared.
            cube(&mut s, "Cube", [200.0, 0.0, 0.0]);
            let (dropped, other, stale) = first(&mut s);
            cube(&mut s, "Cube 2", [200.0, 0.0, 40.0]);
            assert!(!finished(&mut s, stale));
            let stats = drain(&mut s, sheet);
            assert_eq!((stats[&dropped], stats[&other]), if old { ((3, 1), (0, 1)) } else { ((1, 1), (0, 1)) });
        }
    }

    #[test]
    fn a_cancelled_section_view_leaves_its_cut_bodies_to_the_next() {
        for old in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "A", "operation": "new"}));
            run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [0, 30, 0], "body_name": "B", "operation": "new"}));
            let (mut s, sheet, [front, _]) = front_and_top_of(s);
            let section = add_full_section(&mut s, front, 10.0);
            extract(&mut s, sheet).unwrap();
            let cancelled = loop {
                let job = begin(&mut s).unwrap();
                if job.view() == Some(section) {
                    break job.run();
                }
                assert!(finish(&mut s, job.run()));
            };
            cancel(&mut s);
            assert!(!if old { finish_dropping(&mut s, cancelled) } else { finish(&mut s, cancelled) });
            assert_eq!(drain(&mut s, sheet)[&section].0, if old { 2 } else { 0 }, "the cut bodies the section prepares");
        }
    }

    /// Microseconds the views waiting take to draw beside the window after the first view's job was
    /// dropped by a model change, on 40 plates with a hole each and a box the change resizes: the old
    /// code and this one alternated, with the bodies they prepared.
    #[test]
    #[ignore = "prints timings"]
    fn dropped_view_jobs_bench() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
        run(&mut s, "solid.box", json!({"length": "w", "width": 20, "height": 10, "corner": [0, -40, 0], "body_name": "Moving", "operation": "new"}));
        for i in 0..40u32 {
            let (x, y) = (f64::from(i % 8) * 30.0, f64::from(i / 8) * 30.0);
            let name = format!("Plate {i}");
            let plate = json!({"length": 25, "width": 25, "height": 5, "corner": [x, y, 0], "body_name": name.clone(), "operation": "new"});
            run(&mut s, "solid.box", plate);
            let hole = json!({"radius": 4, "height": 7, "base": [x + 12.5, y + 12.5, -1], "operation": "cut", "targets": [name]});
            run(&mut s, "solid.cylinder", hole);
        }
        let (mut s, sheet, _) = front_and_top_of(s);
        extract(&mut s, sheet).unwrap();
        drain(&mut s, sheet);
        let mut width = 20;
        let mut resize = |s: &mut Session| {
            width += 1;
            run(s, "parameters.change", json!({"name": "w", "expression": format!("{width} mm")}));
        };
        let mut sample = |s: &mut Session, old: bool| -> (f64, usize) {
            resize(s);
            extract(s, sheet).unwrap();
            let stale = begin(s).unwrap().run();
            resize(s);
            assert!(!if old { finish_dropping(s, stale) } else { finish(s, stale) });
            let started = std::time::Instant::now();
            while let Some(job) = begin(s) {
                assert!(finish(s, job.run()));
            }
            let micros = started.elapsed().as_secs_f64() * 1e6;
            let prepared = extract(s, sheet).unwrap().views.iter().filter_map(|view| view.stats.map(|stats| stats.prepared)).sum();
            (micros, prepared)
        };
        let (mut times, mut prepared) = ([Vec::new(), Vec::new()], [0, 0]);
        for round in 0..16 {
            let old = round % 2 == 1;
            let (micros, bodies) = sample(&mut s, old);
            times[usize::from(old)].push(micros);
            prepared[usize::from(old)] = bodies;
        }
        let shown = extract(&mut s, sheet).unwrap();
        assert_eq!(bytes(&shown.scene), bytes(&built(&s, sheet).scene));
        let median = |t: &mut Vec<f64>| {
            t.sort_by(f64::total_cmp);
            format!("{:.0} ({:.0}-{:.0})", t[t.len() / 2], t[0], t[t.len() - 1])
        };
        println!("| Views drawn after a dropped job | old µs median (range) | new µs median (range) | bodies prepared old | new |");
        let (new, old) = (median(&mut times[0]), median(&mut times[1]));
        println!("| 41 bodies, front and top | {old} | {new} | {} | {} |", prepared[1], prepared[0]);
    }
}

/// A view's own kinds and limits pick its automatic marks (#32487): four Ø6 holes on a ring and a
/// Ø16 hole in its middle draw five crosses and a bolt circle. Bolt circles off leaves the crosses;
/// a smallest radius of 5 keeps the Ø16 only; a largest of 3 keeps the ring, a limit holding its own
/// radius. Kinds left out of a call keep what the view had. Inherit drops them, back to the
/// drawing's. Each call is one undo step, inspect says what the view draws now, and the provider's
/// sheet stays the one-shot build's.
#[test]
fn automatic_marks_keep_to_their_kinds_and_radius_limits() {
    let (mut s, sheet, front) = bolted_sized(&[[75.0, 50.0, 3.0], [50.0, 75.0, 3.0], [25.0, 50.0, 3.0], [50.0, 25.0, 3.0], [50.0, 50.0, 8.0]]);
    let view = ids::encode(front);
    let set = |s: &mut Session, kinds: Value| run(s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true, "kinds": kinds}));
    let counts = |s: &mut Session| {
        let scene = settled(s, sheet).scene;
        assert_eq!(bytes(&scene), bytes(&built(s, sheet).scene));
        let (crosses, circles) = crosses_and_circles(&scene, front);
        (crosses.len(), circles.len())
    };
    assert_eq!(counts(&mut s), (5, 1), "every kind, as before");
    let reply = set(&mut s, json!({"bolt_circles": false}));
    assert_eq!(
        (reply["changed"].clone(), reply["own_kinds"].clone(), reply["kinds"]["bolt_circles"].clone()),
        (json!(true), json!(true), json!(false))
    );
    assert!(reply["bolt_circles"].as_array().is_none_or(Vec::is_empty), "no bolt circles listed while they aren't drawn: {reply}");
    assert_eq!(counts(&mut s), (5, 0));
    set(&mut s, json!({"min_radius_mm": 5}));
    assert_eq!(counts(&mut s), (1, 0), "the Ø16 only; bolt circles stay off");
    set(&mut s, json!({"min_radius_mm": 0, "max_radius_mm": 3, "bolt_circles": true}));
    assert_eq!(counts(&mut s), (4, 1), "the ring, its radius at the limit");
    assert_eq!(set(&mut s, json!({"max_radius_mm": 3}))["changed"], false, "nothing new: no undo step");
    let reply = run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true, "inherit": true}));
    assert_eq!((reply["changed"].clone(), reply.get("own_kinds").cloned()), (json!(true), None));
    assert_eq!(counts(&mut s), (5, 1));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(counts(&mut s), (4, 1), "undo brings its own kinds back");
    let saved: Value = serde_json::from_str(&s.drawing("test").unwrap().to_json().unwrap()).unwrap();
    let marks = saved["views"].as_array().unwrap().iter().find(|v| v["id"] == json!(view)).unwrap()["centre_marks"].clone();
    assert_eq!(marks["kinds"]["max_radius_mm"], json!(3.0), "{marks}");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for bad in [
        json!({"view": view, "enabled": true, "kinds": {"min_arc_deg": 400}}),
        json!({"view": view, "enabled": true, "kinds": {"min_radius_mm": 5, "max_radius_mm": 4}}),
        json!({"view": view, "enabled": true, "kinds": {"slots": true}}),
        json!({"view": view, "enabled": true, "kinds": {}, "inherit": true}),
        json!({"view": view, "enabled": false, "kinds": {"holes": false}}),
    ] {
        assert!(s.execute("drawing.auto_center_mark.set", &bad).is_err(), "{bad}");
        assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "{bad}");
    }
}

/// A boss's rim is a round edge, not a hole (#32487): a plate with a Ø6 hole and a Ø12 boss draws
/// two crosses; round edges off keeps the hole's only, and holes off with round edges on keeps the
/// boss's only.
#[test]
fn automatic_marks_tell_a_boss_from_a_hole() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 100, "body_name": "Plate"}));
    let hole = json!({"radius": 3, "height": 22, "base": [75, -1, 25], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": "Hole"});
    run(&mut s, "solid.cylinder", hole);
    let boss = json!({"radius": 6, "height": 8, "base": [25, -8, 75], "axis": "Y", "operation": "join", "targets": ["Plate"], "name": "Boss"});
    run(&mut s, "solid.cylinder", boss);
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    let crosses = |s: &mut Session, kinds: Value| {
        run(s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true, "kinds": kinds}));
        let scene = settled(s, sheet).scene;
        assert_eq!(bytes(&scene), bytes(&built(s, sheet).scene));
        crosses_and_circles(&scene, front).0.len()
    };
    assert_eq!(crosses(&mut s, json!({"holes": true, "rounds": true})), 2, "the hole and the boss");
    assert_eq!(crosses(&mut s, json!({"rounds": false})), 1, "the hole only");
    assert_eq!(crosses(&mut s, json!({"holes": false, "rounds": true})), 1, "the boss only");
    assert_eq!(crosses(&mut s, json!({"rounds": false})), 0, "neither");
}

/// The drawing's kinds reach each view that sets none of its own, and only those (#32487); its
/// change alone redraws the sheet. The command changes only what it names, in one undo step, and
/// back at the default the drawing saves no rule. A limit out of range, or a key the rule doesn't
/// have, is refused with the drawing unchanged.
#[test]
fn automatic_mark_defaults_change_only_what_they_name_in_one_undo_step() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]]);
    let defaults = "drawing.auto_center_mark.defaults";
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let counts = |s: &mut Session| {
        let scene = settled(s, sheet).scene;
        assert_eq!(bytes(&scene), bytes(&built(s, sheet).scene));
        let (crosses, circles) = crosses_and_circles(&scene, front);
        (crosses.len(), circles.len())
    };
    assert_eq!(counts(&mut s), (4, 1));
    let reply = run(&mut s, defaults, json!({"kinds": {"bolt_circles": false}}));
    assert_eq!((reply["changed"].clone(), reply["own"].clone(), reply["new_views"].clone()), (json!(["bolt_circles"]), json!(true), json!(false)));
    assert_eq!(counts(&mut s), (4, 0), "the view follows the drawing's");
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true, "kinds": {"bolt_circles": true}}));
    assert_eq!(counts(&mut s), (4, 1));
    run(&mut s, defaults, json!({"kinds": {"holes": false}}));
    assert_eq!(counts(&mut s), (4, 1), "a view with kinds of its own keeps them");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.drawing("test").unwrap().auto_centres().kinds.holes, "one undo step");
    let unchanged = s.drawing("test").unwrap().to_json().unwrap();
    for bad in [json!({"kinds": {"min_arc_deg": -1}}), json!({"kinds": {"max_radius_mm": 2e6}}), json!({"slots": true})] {
        assert!(s.execute(defaults, &bad).is_err(), "{bad}");
        assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), unchanged, "{bad}");
    }
    let reply = run(&mut s, defaults, json!({"kinds": {"bolt_circles": true}}));
    assert_eq!((reply["changed"].clone(), reply["own"].clone()), (json!(["bolt_circles"]), json!(false)));
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true, "inherit": true}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "back at the default: saved as before");
}

/// A fillet's quarter arc seen face on gets a mark at its centre only when the view's least arc
/// angle takes it (#32487): none at 360 (whole circles only, as before) or 91 degrees, one at 90, on
/// the arc's centre, none with round edges off. An arc's rim can be excluded like a whole one's,
/// and stays hidden while the limit changes.
#[test]
fn fillet_arcs_get_marks_from_the_arc_limit() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[100, 25, 20]], "radius": 5, "body": "Block"}));
    let (mut s, sheet, [front, _]) = front_and_top_of(s);
    let view = ids::encode(front);
    let set = |s: &mut Session, kinds: Value| run(s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true, "kinds": kinds}));
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    let crosses = |s: &mut Session| {
        let scene = settled(s, sheet).scene;
        assert_eq!(bytes(&scene), bytes(&built(s, sheet).scene));
        crosses_and_circles(&scene, front).0
    };
    assert!(crosses(&mut s).is_empty(), "whole circles only, as before");
    set(&mut s, json!({"min_arc_deg": 91}));
    assert!(crosses(&mut s).is_empty(), "a quarter arc is short of 91 degrees");
    set(&mut s, json!({"min_arc_deg": 90}));
    let found = crosses(&mut s);
    let centre = paper_of(&s, sheet, front, Vec3::new(95.0, 0.0, 15.0));
    assert!(found.len() == 1 && found[0].dist(centre) < 1e-6, "{found:?} {centre:?}");
    set(&mut s, json!({"rounds": false}));
    assert!(crosses(&mut s).is_empty(), "arcs are round edges");
    set(&mut s, json!({"rounds": true}));
    let on_arc = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": view, "edge": [95.0 + on_arc, 0.0, 15.0 + on_arc]}));
    assert!(crosses(&mut s).is_empty(), "its rim excluded");
    set(&mut s, json!({"min_arc_deg": 45}));
    assert!(crosses(&mut s).is_empty(), "still hidden at another limit");
}

/// New views start with automatic marks only when the drawing's rule says so (#32487): without it
/// every new view starts without them, as before; with it a base view starts with them on, a
/// projected view as its parent has them, in the same undo step as the view. A view copied alone to
/// another sheet keeps the kinds its parent gave it, as its own.
#[test]
fn new_and_dependent_views_take_the_automatic_rule() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 52, "base": [50, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Block"]}));
    let drawing = run(&mut s, "drawing.create", json!({}));
    let sheet = drawing["sheets"][0]["id"].clone();
    let base = |s: &mut Session| run(s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1"}))["view"].clone();
    let on = |s: &mut Session, view: &Value| run(s, "drawing.auto_center_mark.inspect", json!({"view": view}))["enabled"] == json!(true);
    let plain = base(&mut s);
    assert!(!on(&mut s, &plain), "no rule: a new view starts without them");
    run(&mut s, "drawing.auto_center_mark.defaults", json!({"new_views": true}));
    let front = base(&mut s);
    assert!(on(&mut s, &front));
    let right = run(&mut s, "drawing.view.projected", json!({"parent": front, "side": "right"}))["view"].clone();
    assert!(on(&mut s, &right), "as its parent has them");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.drawing("test").unwrap().view(ids::decode(right.as_str().unwrap()).unwrap()).is_none(), "one undo step with the view");
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": front, "enabled": true, "kinds": {"axes": false}}));
    let right = run(&mut s, "drawing.view.projected", json!({"parent": front, "side": "right"}))["view"].clone();
    let inspected = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": right}));
    assert_eq!((inspected["kinds"]["axes"].clone(), inspected.get("own_kinds").cloned()), (json!(false), None), "it follows its parent's, live");
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": plain, "enabled": false}));
    let off = run(&mut s, "drawing.view.projected", json!({"parent": plain, "side": "right"}))["view"].clone();
    assert!(!on(&mut s, &off), "a parent without them: its child starts without them");
    let other = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": right, "sheet": other}))["view"].clone();
    let copied = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": copy}));
    assert_eq!((copied["kinds"]["axes"].clone(), copied["own_kinds"].clone()), (json!(false), json!(true)), "{copied}");
}

/// A click on an automatic mark's arm hides that mark (#32487): `drawing.auto_center_mark.hide`
/// excludes its first rim, in one undo step, and the mark stays hidden while the view's kinds
/// change. The bolt circle stays while any of its holes' marks isn't hidden. A point on no mark,
/// a band out of range, or a view without automatic marks is refused with the drawing unchanged.
#[test]
fn reapplying_the_rule_keeps_marks_hidden_by_a_click_hidden() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [50.0, 75.0], [25.0, 50.0], [50.0, 25.0]]);
    let view = ids::encode(front);
    let counts = |s: &mut Session| {
        let (crosses, circles) = crosses_and_circles(&settled(s, sheet).scene, front);
        (crosses.len(), circles.len())
    };
    assert_eq!(counts(&mut s), (4, 1));
    // The hole at (75, 50) is 1.5 mm across on paper at 1:2; its arm runs 2 mm past that.
    let centre = paper_of(&s, sheet, front, Vec3::new(75.0, 0.0, 50.0));
    let arm = centre + Vec2::new(2.5, 0.0);
    let found = automatic_mark_at(&mut s, front, arm, 0.5).unwrap().unwrap();
    assert_eq!(found.view, front);
    assert!(!found.line, "a mark, not a line");
    assert!(
        found
            .items
            .iter()
            .any(|item| matches!(item, Item::Stroke { path, .. } if path.iter().any(|seg| seg.point_at(seg.closest_param(arm)).dist(arm) < 1e-6)))
    );
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for bad in [json!({"view": view, "at": [5.0, 5.0]}), json!({"view": view, "at": [arm.x, arm.y], "band_mm": 60})] {
        assert!(s.execute("drawing.auto_center_mark.hide", &bad).is_err(), "{bad}");
        assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "{bad}");
    }
    let reply = run(&mut s, "drawing.auto_center_mark.hide", json!({"view": view, "at": [arm.x, arm.y]}));
    assert_eq!((reply["changed"].clone(), reply["exclusions"].as_array().map(Vec::len)), (json!(true), Some(1)), "{reply}");
    assert_eq!(counts(&mut s), (3, 1), "that mark only; the bolt circle stays");
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true, "kinds": {"min_radius_mm": 1, "bolt_circles": true}}));
    assert_eq!(counts(&mut s), (3, 1), "still hidden once the kinds change");
    run(&mut s, "drawing.auto_center_mark.defaults", json!({"kinds": {"axes": false}}));
    assert_eq!(counts(&mut s), (3, 1), "and once the drawing's do");
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(counts(&mut s), (4, 1), "one undo step brings it back");
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": false}));
    assert!(s.execute("drawing.auto_center_mark.hide", &json!({"view": view, "at": [arm.x, arm.y]})).is_err(), "marks off");
}

/// A mark hidden at a point (#32487) and one hidden by the rim the sheet names (#34859) are the same
/// thing: the view keeps the one rim, as drawings saved before the kinds do, it stays hidden once the
/// file is reopened, and `include` brings it back by its rim or with `all`.
#[test]
fn a_mark_hidden_at_a_point_or_by_its_rim_is_saved_and_brought_back_the_same_way() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [25.0, 50.0]]);
    let view = ids::encode(front);
    let drawing = s.drawing("test").unwrap().id;
    let crosses = |s: &mut Session| crosses_and_circles(&settled(s, sheet).scene, front).0.len();
    let kept = |s: &Session| serde_json::to_value(&s.drawing("test").unwrap().view(front).unwrap().centre_marks).unwrap();
    assert_eq!(crosses(&mut s), 2);
    // The hole at (75, 50) is 1.5 mm across on paper at 1:2; its arm runs 2 mm past that.
    let arm = paper_of(&s, sheet, front, Vec3::new(75.0, 0.0, 50.0)) + Vec2::new(2.5, 0.0);
    let reference = serde_json::to_value(automatic_mark_at(&mut s, front, arm, 0.5).unwrap().unwrap().reference).unwrap();

    run(&mut s, "drawing.auto_center_mark.hide", json!({"view": view, "at": [arm.x, arm.y]}));
    let at_a_point = kept(&s);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": view, "reference": reference}));
    assert_eq!(kept(&s), at_a_point, "either way keeps the same");
    assert_eq!(at_a_point, json!({"exclude": [reference]}), "its rim and nothing else");

    let mut opened = reopened(&mut s, drawing, "hidden-mark.solidcraft");
    assert_eq!((crosses(&mut opened), kept(&opened)), (1, at_a_point), "hidden in the file too");
    run(&mut opened, "drawing.auto_center_mark.include", json!({"view": view, "reference": reference}));
    assert_eq!(crosses(&mut opened), 2, "back by its rim");
    run(&mut opened, "edit.undo", json!({}));
    run(&mut opened, "drawing.auto_center_mark.include", json!({"view": view, "all": true}));
    assert_eq!(crosses(&mut opened), 2, "back with all of them");
}

/// A mark is hidden at a point as soon as its file is open (#32487), before anything has drawn the
/// sheet: the command draws what it reads. A deferred drawing holds its views until it is updated, so
/// there it is refused, says which command to run, and hides the mark after that.
#[test]
fn a_mark_is_hidden_at_a_point_before_the_opened_sheet_is_drawn() {
    let (mut s, sheet, front) = bolted(&[[75.0, 50.0], [25.0, 50.0]]);
    let drawing = s.drawing("test").unwrap().id;
    let crosses = |s: &mut Session| crosses_and_circles(&settled(s, sheet).scene, front).0.len();
    assert_eq!(crosses(&mut s), 2);
    // The hole at (75, 50) is 1.5 mm across on paper at 1:2; its arm runs 2 mm past that.
    let arm = paper_of(&s, sheet, front, Vec3::new(75.0, 0.0, 50.0)) + Vec2::new(2.5, 0.0);
    let hide = json!({"view": ids::encode(front), "at": [arm.x, arm.y]});

    let mut opened = reopened(&mut s, drawing, "hide-at-once.solidcraft");
    assert!(opened.drawing_scenes.views.is_empty(), "nothing has drawn the sheet");
    let reply = run(&mut opened, "drawing.auto_center_mark.hide", hide.clone());
    assert_eq!((reply["changed"].clone(), reply["exclusions"].as_array().map(Vec::len)), (json!(true), Some(1)), "{reply}");
    assert_eq!(crosses(&mut opened), 1, "that mark only");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(crosses(&mut opened), 2, "one undo step brings it back");

    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    let mut held = reopened(&mut s, drawing, "hide-held.solidcraft");
    let refused = held.execute("drawing.auto_center_mark.hide", &hide).unwrap_err().to_string();
    assert!(refused.contains("drawing.update"), "{refused}");
    run(&mut held, "drawing.update", json!({}));
    run(&mut held, "drawing.auto_center_mark.hide", hide);
    assert_eq!(crosses(&mut held), 1, "hidden once updated");
}

/// A hole edited past the view's largest radius loses its mark, and one edited back gets it again
/// (#32487): the limit is read from the model each time the sheet is drawn.
#[test]
fn a_hole_edited_past_the_radius_limit_loses_its_mark() {
    let (mut s, sheet, front) = bolted(&[[50.0, 50.0]]);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(front), "enabled": true, "kinds": {"max_radius_mm": 4}}));
    let crosses = |s: &mut Session| crosses_and_circles(&settled(s, sheet).scene, front).0.len();
    assert_eq!(crosses(&mut s), 1);
    in_the_model(&mut s, "timeline.edit", json!({"feature": "Bolt0", "set": {"radius": 5}}));
    assert_eq!(crosses(&mut s), 0, "Ø10 is past a largest radius of 4");
    in_the_model(&mut s, "timeline.edit", json!({"feature": "Bolt0", "set": {"radius": 4}}));
    assert_eq!(crosses(&mut s), 1, "at the limit again");
}

/// Holes laid out as a full rectangular grid get a chain-dashed centre line through each row and
/// each column once the view's kinds take hole patterns. The kind is off by default, so the same
/// view drew only its six crosses before. A 3 x 2 grid at x = 20, 50, 80 and z = 30, 70: two rows
/// and three columns, each from its first hole to its last and on past each end by the hole's
/// radius at 1:2 and the style's 2 mm extension (3 * 0.5 + 2 = 3.5), as the hole's own cross
/// reaches. A line stays while any of its holes' marks isn't hidden, and the kind goes off again in
/// one undo step.
#[test]
fn hole_grids_draw_centre_lines_through_their_rows_and_columns() {
    let grid: Vec<[f64; 2]> = [30.0, 70.0].iter().flat_map(|z| [20.0, 50.0, 80.0].map(|x| [x, *z])).collect();
    let (mut s, sheet, front) = bolted(&grid);
    let view = ids::encode(front);
    let before = settled(&mut s, sheet).scene;
    assert!(automatic_lines(&before, front).is_empty(), "no grid lines by default");
    assert_eq!(automatic_scene_groups(&before, front).len(), 6, "six crosses");

    let reply = run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true, "kinds": {"patterns": true}}));
    assert_eq!(reply["kinds"]["patterns"], true, "{reply}");
    let listed = reply["grid_lines"].as_array().cloned().unwrap_or_default();
    let mut marks: Vec<u64> = listed.iter().filter_map(|line| line["marks"].as_u64()).collect();
    marks.sort_unstable();
    assert_eq!(marks, vec![2, 2, 2, 3, 3], "inspect lists the lines: {reply}");
    let scene = settled(&mut s, sheet).scene;
    assert_eq!(bytes(&scene), bytes(&built(&s, sheet).scene));
    assert_eq!(automatic_scene_groups(&scene, front).len(), 11, "six crosses and five lines");
    let lines = automatic_lines(&scene, front);
    assert_eq!(lines.len(), 5, "{lines:?}");
    let at = |x: f64, z: f64| paper_of(&s, sheet, front, Vec3::new(x, 0.0, z));
    let runs = [
        [(20.0, 30.0), (80.0, 30.0)],
        [(20.0, 70.0), (80.0, 70.0)],
        [(20.0, 30.0), (20.0, 70.0)],
        [(50.0, 30.0), (50.0, 70.0)],
        [(80.0, 30.0), (80.0, 70.0)],
    ];
    for [(xa, za), (xb, zb)] in runs {
        let (a, b) = (at(xa, za), at(xb, zb));
        let way = (b - a) * (1.0 / a.dist(b));
        let (a, b) = (a - way * 3.5, b + way * 3.5);
        let found = lines.iter().any(|[p, q]| (p.dist(a) < 1e-6 && q.dist(b) < 1e-6) || (p.dist(b) < 1e-6 && q.dist(a) < 1e-6));
        assert!(found, "a line from ({xa}, {za}) to ({xb}, {zb}): {lines:?}");
    }

    // Every mark of the lower row hidden: its line goes, and each column keeps its upper hole.
    for x in [20.0, 50.0, 80.0] {
        run(&mut s, "drawing.auto_center_mark.exclude", json!({"view": view, "edge": [x + 3.0, 0.0, 30.0]}));
    }
    assert_eq!(automatic_lines(&settled(&mut s, sheet).scene, front).len(), 4);

    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true, "kinds": {"patterns": false}}));
    assert!(automatic_lines(&settled(&mut s, sheet).scene, front).is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(automatic_lines(&settled(&mut s, sheet).scene, front).len(), 4);
}

/// The Dimension tool reads an automatic mark as the hole centre it marks (#32487): on a cross's
/// arm, its hole's centre, named by the rim a click there would hide. On a hole-grid line, within
/// its reach past an end hole, that hole's centre; between its holes, nothing, as the whole line
/// names no model line. Three Ø6 holes in a row at 1:2: each circle is 1.5 mm round on paper and
/// each arm and line end runs 2 mm past it.
#[test]
fn the_dimension_lookup_reads_an_automatic_mark_as_the_hole_centre_it_marks() {
    let (mut s, sheet, front) = bolted(&[[20.0, 30.0], [50.0, 30.0], [80.0, 30.0]]);
    // Settled first: where a view draws a point is read from the settled sheet's views.
    settled(&mut s, sheet);
    let at = |s: &Session, x: f64| paper_of(s, sheet, front, Vec3::new(x, 0.0, 30.0));
    let (left, middle, right) = (at(&s, 20.0), at(&s, 50.0), at(&s, 80.0));
    // The middle hole's arm square to the row, 2.5 mm from its centre.
    let way = (right - middle) * (1.0 / middle.dist(right));
    let arm = middle + Vec2::new(-way.y, way.x) * 2.5;
    let hit = centre_at(&mut s, sheet, arm, 0.5).unwrap().unwrap();
    assert!(matches!(hit.object, CentreObject::Automatic(_, 0)), "{hit:?}");
    assert!(hit.centre.is_some_and(|centre| centre.dist(middle) < 1e-6), "{hit:?}");
    let rim = automatic_mark_at(&mut s, front, arm, 0.5).unwrap().map(|mark| mark.reference);
    assert_eq!(hit.rim, rim, "the rim a click there hides");

    // Hole grid lines only: the row's line, with no cross on its holes.
    let view = ids::encode(front);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true, "kinds": {"patterns": true, "holes": false}}));
    settled(&mut s, sheet);
    let past = right + way * 3.0;
    let end = centre_at(&mut s, sheet, past, 0.5).unwrap().unwrap();
    assert!(matches!(end.object, CentreObject::Automatic(..)) && end.rim.is_some(), "{end:?}");
    assert!(end.centre.is_some_and(|centre| centre.dist(right) < 1e-6), "the right hole's centre: {end:?}");
    let before = centre_at(&mut s, sheet, left - way * 3.0, 0.5).unwrap().unwrap();
    assert!(before.centre.is_some_and(|centre| centre.dist(left) < 1e-6), "the left hole's centre: {before:?}");
    assert_ne!(before.object, end.object, "each end is its own");
    assert_eq!(centre_at(&mut s, sheet, (left + middle) * 0.5, 0.5).unwrap(), None, "between holes, nothing");
}

/// Hole grid lines follow the drawing's defaults, and only full grids get them: a square of four
/// holes on one circle is left to its bolt circle (its four lines drawn once bolt circles are off),
/// a row of three evenly spaced is one line, and an uneven row, a stagger and a grid with a place
/// missing get none. Each hole keeps its cross whatever the lines do.
#[test]
fn hole_grid_lines_follow_the_drawing_and_leave_a_square_to_its_bolt_circle() {
    let drawn = |centres: &[[f64; 2]], kinds: Value| -> (usize, usize, usize) {
        let (mut s, sheet, front) = bolted(centres);
        let reply = run(&mut s, "drawing.auto_center_mark.defaults", json!({"kinds": kinds}));
        assert!(reply["changed"].as_array().is_some_and(|changed| changed.contains(&json!("patterns"))), "{reply}");
        let scene = settled(&mut s, sheet).scene;
        let lines = automatic_lines(&scene, front).len();
        let (crosses, circles) = crosses_and_circles(&scene, front);
        (crosses.len() - lines, lines, circles.len())
    };
    let on = || json!({"patterns": true});
    let square = [[30.0, 30.0], [70.0, 30.0], [30.0, 70.0], [70.0, 70.0]];
    assert_eq!(drawn(&square, on()), (4, 0, 1), "a square of four is its bolt circle");
    assert_eq!(drawn(&square, json!({"patterns": true, "bolt_circles": false})), (4, 4, 0));
    assert_eq!(drawn(&[[20.0, 50.0], [50.0, 50.0], [80.0, 50.0]], on()), (3, 1, 0), "a row");
    assert_eq!(drawn(&[[20.0, 50.0], [50.0, 50.0], [90.0, 50.0]], on()), (3, 0, 0), "an uneven row");
    assert_eq!(drawn(&[[20.0, 30.0], [50.0, 30.0], [80.0, 30.0], [35.0, 70.0], [65.0, 70.0]], on()), (5, 0, 0), "a stagger");
    assert_eq!(drawn(&[[20.0, 30.0], [50.0, 30.0], [80.0, 30.0], [20.0, 70.0], [50.0, 70.0]], on()), (5, 0, 0), "a place missing");
}

/// A pitch circle's radial pieces each name the hole whose ray they lie on, by the ways its radial
/// lines had before gaps were cut: when a gap takes all of the first hole's line, the second hole's
/// pieces still name the second hole, not the first (#32487).
#[test]
fn a_radial_piece_keeps_its_hole_when_a_gap_takes_another_holes_line() {
    let centre = Vec2::new(100.0, 100.0);
    let line = |a: Vec2, b: Vec2| Item::Stroke { path: vec![Seg2::Line { a, b }], closed: false, width_mm: 0.25, pattern: None };
    let half = |start: f64| Item::Stroke {
        path: vec![Seg2::Arc { center: centre, radius: 30.0, start, sweep: std::f64::consts::PI }],
        closed: false,
        width_mm: 0.25,
        pattern: None,
    };
    let round = |item: &Item| matches!(item, Item::Stroke { path, .. } if path.iter().all(|seg| matches!(seg, Seg2::Arc { .. })));
    let ways = [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(-1.0, 0.0)];
    // Hole 0's line (+x) is gone; hole 1's (+y) is in two pieces; hole 2's (-x) is whole.
    let items = [
        half(0.0),
        half(std::f64::consts::PI),
        line(Vec2::new(100.0, 125.0), Vec2::new(100.0, 128.0)),
        line(Vec2::new(100.0, 131.0), Vec2::new(100.0, 135.0)),
        line(Vec2::new(75.0, 100.0), Vec2::new(65.0, 100.0)),
    ];
    assert_eq!(radial_rays(&items, centre, round, &ways), [None, None, Some(1), Some(1), Some(2)]);
    assert_eq!(radial_rays(&items, centre, round, &[]), [None; 5], "with no rays known, no hole is named");
}

/// Adding, editing (`overshoot_mm`), or removing a hole centre mark on a settled sheet invalidates
/// cached linear dimensions on that view and refreshes the view's centre strokes before relayout so
/// the extension line starts past the updated centre mark end (and matches one-shot `build`).
#[test]
fn centre_mark_add_edit_and_remove_invalidate_cached_linear_dimensions() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 6, "corner": [-50, -30, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-20, 0, 6], "direction": [0, 0, -1], "diameter": 8, "targets": ["Plate"]}));
    run(&mut s, "solid.hole", json!({"position": [20, 0, 6], "direction": [0, 0, -1], "diameter": 12, "targets": ["Plate"]}));
    run(&mut s, "drawing.create", json!({}));
    let view_out = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [200, 150]}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let (rim_a, rim_b) = {
        let state = s.model.state();
        let mesh = state.body("Plate").unwrap().mesh();
        let at_xy = |cx: f64, r: f64| {
            mesh.edges
                .iter()
                .position(|l| !l.is_empty() && l.iter().all(|p| (p.z - 6.0).abs() < 1e-4 && (cad_geom::det::hypot(p.x - cx, p.y) - r).abs() < 1e-3))
                .unwrap()
        };
        (at_xy(-20.0, 4.0), at_xy(20.0, 6.0))
    };
    let added = run(
        &mut s,
        "drawing.dimension.add",
        json!({
            "view": view_out["view"],
            "kind": {
                "linear": {
                    "a": {"centre": {"body": "Plate", "index": rim_a}},
                    "b": {"centre": {"body": "Plate", "index": rim_b}},
                    "direction": "horizontal"
                }
            },
            "line_through_mm": [200, 195]
        }),
    );
    let dim_id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    let left_ext_y = |s: &Session| {
        let entry = s.drawing_scenes.dimensions.get(&dim_id).expect("dimension cached");
        entry.drawn.layout.lines.iter().find(|(role, _)| *role == crate::drawing_dimension_paper::LineRole::Extension).expect("extension line").1[0].y
    };

    // 1. Settle with no centre marks: extension starts 1.0 mm above the hole centre (view-local y = 1.0).
    let initial = settled(&mut s, sheet);
    assert!(initial.stale_dimensions.is_empty());
    assert!((left_ext_y(&s) - 1.0).abs() < 1e-4, "no mark: {}", left_ext_y(&s));
    assert_eq!(bytes(&initial.scene), bytes(&built(&s, sheet).scene));

    // 2. Add a centre mark (R4 + 2 mm overshoot) on the settled sheet -> dimension becomes stale and
    // refreshes to y = 4 + 2 + 1 = 7.0.
    let mark =
        run(&mut s, "drawing.center_mark.add", json!({"view": view_out["view"], "edge": {"body": "Plate", "index": rim_a}, "overshoot_mm": 2.0}));
    assert!(extract(&mut s, sheet).unwrap().stale_dimensions.contains(&dim_id), "add must invalidate cached linear dimension");
    let after_add = settled(&mut s, sheet);
    assert!((left_ext_y(&s) - 7.0).abs() < 1e-4, "after add: {}", left_ext_y(&s));
    assert_eq!(bytes(&after_add.scene), bytes(&built(&s, sheet).scene));

    // 3. Edit overshoot_mm from 2 to 10 on the settled sheet -> dimension becomes stale and
    // refreshes to y = 4 + 10 + 1 = 15.0.
    run(&mut s, "drawing.center_mark.edit", json!({"mark": mark["mark"], "overshoot_mm": 10.0}));
    assert!(extract(&mut s, sheet).unwrap().stale_dimensions.contains(&dim_id), "edit must invalidate cached linear dimension");
    let after_edit = settled(&mut s, sheet);
    assert!((left_ext_y(&s) - 15.0).abs() < 1e-4, "after edit: {}", left_ext_y(&s));
    assert_eq!(bytes(&after_edit.scene), bytes(&built(&s, sheet).scene));

    // 4. Remove the centre mark on the settled sheet -> dimension becomes stale and returns to y = 1.0.
    run(&mut s, "drawing.center_mark.remove", json!({"mark": mark["mark"]}));
    assert!(extract(&mut s, sheet).unwrap().stale_dimensions.contains(&dim_id), "remove must invalidate cached linear dimension");
    let after_remove = settled(&mut s, sheet);
    assert!((left_ext_y(&s) - 1.0).abs() < 1e-4, "after remove: {}", left_ext_y(&s));
    assert_eq!(bytes(&after_remove.scene), bytes(&built(&s, sheet).scene));
}

/// A plate 100 x 60 x 6 mm about the origin, with a hole of each diameter at each place of `holes`,
/// drawn at 1:2 as [`front_and_top`] draws its block: the sheet, the front view (the holes seen from
/// the side), the top view projected from it (seen face on), and each hole's upper rim.
fn holed_plate(holes: &[(f64, f64, f64)]) -> (Session, u64, [u64; 2], Vec<usize>) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 6, "corner": [-50, -30, 0], "body_name": "Plate"}));
    for (x, y, diameter) in holes {
        run(&mut s, "solid.hole", json!({"position": [x, y, 6], "direction": [0, 0, -1], "diameter": diameter, "targets": ["Plate"]}));
    }
    let state = s.model.state();
    let mesh = state.body("Plate").unwrap().mesh();
    let rim = |&(x, y, diameter): &(f64, f64, f64)| {
        let on = |p: &cad_values::Vec3| (p.z - 6.0).abs() < 1e-4 && (cad_geom::det::hypot(p.x - x, p.y - y) - diameter / 2.0).abs() < 1e-3;
        mesh.edges.iter().position(|line| !line.is_empty() && line.iter().all(on)).unwrap()
    };
    let rims = holes.iter().map(rim).collect();
    let (s, sheet, views) = front_and_top_of(s);
    (s, sheet, views, rims)
}

/// A linear dimension from a hole's centre is read again when what its view's automatic marks are
/// drawn from changes away from the view (#32487): the drawing's centre style, the drawing's kinds, and
/// the kinds of the view it is projected from. Its extension line then starts 1 mm past the mark as the
/// mark is drawn, and the settled sheet is the one a one-shot build draws.
#[test]
fn a_centre_dimension_follows_the_style_and_the_kinds_its_marks_follow() {
    let (mut s, sheet, [front, top], rims) = holed_plate(&[(-20.0, 0.0, 8.0), (20.0, 0.0, 12.0)]);
    run(&mut s, "drawing.auto_center_mark.set", json!({"view": ids::encode(top), "enabled": true}));
    let centre = |rim: usize| json!({"centre": {"body": "Plate", "index": rim}});
    let across = json!({"linear": {"a": centre(rims[0]), "b": centre(rims[1]), "direction": "horizontal"}});
    let added = run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(top), "kind": across, "line_through_mm": [150, 250]}));
    let dimension = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    // How far above the hole's centre, at the view's own, the first extension line starts.
    let starts = |s: &Session| {
        let entry = s.drawing_scenes.dimensions.get(&dimension).expect("the dimension is kept");
        entry.drawn.layout.lines.iter().find(|(role, _)| *role == crate::drawing_dimension_paper::LineRole::Extension).expect("extension line").1[0].y
    };
    settled(&mut s, sheet);
    assert!((starts(&s) - 5.0).abs() < 1e-4, "the hole is r 2 on paper, its mark 2 mm past it: {}", starts(&s));

    let (style, defaults, set) = ("drawing.center_style.set", "drawing.auto_center_mark.defaults", "drawing.auto_center_mark.set");
    let parent = ids::encode(front);
    for (command, params, want) in [
        (style, json!({"extension_mm": 10}), 13.0),
        (defaults, json!({"kinds": {"holes": false}}), 1.0),
        (defaults, json!({"kinds": {"holes": true}}), 13.0),
        (set, json!({"view": parent, "enabled": true, "kinds": {"holes": false}}), 1.0),
        (set, json!({"view": parent, "enabled": true, "inherit": true}), 13.0),
        // With a gap in the mark, past its arm's outer end still.
        (style, json!({"gap_mm": 1, "mark_mm": 2}), 13.0),
    ] {
        run(&mut s, command, params.clone());
        assert!(extract(&mut s, sheet).unwrap().stale_dimensions.contains(&dimension), "{command} {params} must have it read again");
        let now = settled(&mut s, sheet);
        assert!((starts(&s) - want).abs() < 1e-4, "after {command} {params}: {} is not {want}", starts(&s));
        assert!(bytes(&now.scene) == bytes(&built(&s, sheet).scene), "after {command} {params}: the settled sheet is not the built one");
    }
}

/// Whatever is changed about a drawing's centre marks, lines and pitch circles, its style and its
/// kinds, in whatever order, the settled sheet is the one a one-shot build draws (#32487): nothing a
/// dimension on them reads is missing from what it is kept by. The sheet has each kind of dimension
/// that reads one: linear, between centres, pitch, chain, baseline and ordinate, on the view they are
/// on and the one it is projected from. The same edits on every run.
#[test]
fn centre_dimensions_settle_as_built_after_any_run_of_edits() {
    let holes = [(-20.0, -12.0, 8.0), (20.0, -12.0, 12.0), (20.0, 12.0, 8.0), (-20.0, 12.0, 6.0)];
    let mut applied = 0;
    for start in 1..=3_u64 {
        let (mut s, sheet, [front, top], rims) = holed_plate(&holes);
        let straight = {
            let state = s.model.state();
            let mesh = state.body("Plate").unwrap().mesh();
            let along_y = |p: &cad_values::Vec3| (p.x - 50.0).abs() < 1e-6 && (p.z - 6.0).abs() < 1e-6;
            mesh.edges.iter().position(|line| !line.is_empty() && line.iter().all(along_y)).unwrap()
        };
        let [parent, view] = [front, top].map(ids::encode);
        let rim = |i: usize| json!({"body": "Plate", "index": rims[i]});
        let centre = |i: usize| json!({"centre": rim(i)});
        for on in [&parent, &view] {
            run(&mut s, "drawing.auto_center_mark.set", json!({"view": on, "enabled": true}));
        }
        let mark =
            |s: &mut Session, i: usize| run(s, "drawing.center_mark.add", json!({"view": view, "edge": rim(i), "overshoot_mm": 2}))["mark"].clone();
        let marks = [mark(&mut s, 0), mark(&mut s, 1)];
        let line = run(&mut s, "drawing.center_line.add", json!({"view": view, "a": centre(2), "b": centre(3), "overshoot_mm": 2}))["line"].clone();
        let around = json!({"view": view, "holes": [rim(0), rim(1), rim(2), rim(3)], "overshoot_mm": 2});
        let circle = run(&mut s, "drawing.center_circle.add", around)["circle"].clone();
        let end = json!({"line_end": {"line": line, "end": "a"}});
        for (on, kind) in [
            (&view, json!({"linear": {"a": centre(0), "b": centre(1), "direction": "horizontal"}})),
            (&view, json!({"linear": {"a": centre(3), "b": centre(0), "direction": "vertical"}})),
            (&parent, json!({"linear": {"a": centre(0), "b": centre(1), "direction": "horizontal"}})),
            (&view, json!({"centres": {"a": {"mark": marks[0]}, "b": {"mark": marks[1]}, "direction": "horizontal"}})),
            (&view, json!({"centres": {"a": {"mark": marks[0]}, "b": {"line": line}}})),
            (&view, json!({"pitch": {"circle": circle}})),
            (&view, json!({"chain": {"points": [{"mark": marks[0]}, {"circle": circle}, end], "direction": "horizontal"}})),
            (&view, json!({"baseline": {"origin": [-50, -30, 6], "targets": [{"mark": marks[0]}, {"circle": circle}], "direction": "horizontal"}})),
            (&view, json!({"ordinate": {"origin": [-50, -30, 6], "targets": [{"mark": marks[1]}, end], "direction": "vertical"}})),
        ] {
            run(&mut s, "drawing.dimension.add", json!({"view": on, "kind": kind}));
        }
        let first = settled(&mut s, sheet);
        assert!(bytes(&first.scene) == bytes(&built(&s, sheet).scene), "before any edit");

        let undone_to = s.undo.len();
        let mut seed = start;
        let mut pick = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for step in 0..40 {
            let kinds = json!({"holes": pick(2) == 0, "rounds": pick(2) == 0, "axes": pick(2) == 0, "bolt_circles": pick(2) == 0,
                "patterns": pick(2) == 0, "min_radius_mm": pick(5)});
            let (on, length, one) = (if pick(2) == 0 { &parent } else { &view }, pick(21) as f64 / 2.0, pick(2) as usize);
            let (command, params) = match pick(15) {
                0 | 1 => ("drawing.center_style.set", json!({"extension_mm": length})),
                2 => ("drawing.center_style.set", json!({"gap_mm": pick(3), "mark_mm": 1 + pick(4)})),
                3 | 4 => ("drawing.auto_center_mark.defaults", json!({"kinds": kinds})),
                5 => ("drawing.auto_center_mark.set", json!({"view": on, "enabled": true, "kinds": kinds})),
                6 => ("drawing.auto_center_mark.set", json!({"view": on, "enabled": true, "inherit": true})),
                7 => ("drawing.auto_center_mark.set", json!({"view": on, "enabled": false})),
                8 => ("drawing.auto_center_mark.exclude", json!({"view": view, "edge": rim(pick(4) as usize)})),
                9 => (
                    "drawing.center_mark.edit",
                    json!({"mark": marks[one], "overshoot_mm": length, "end": ["+x", "+y", "-x", "-y"][pick(4) as usize]}),
                ),
                10 => {
                    let edge = if pick(2) == 0 { json!({"body": "Plate", "index": straight}) } else { Value::Null };
                    ("drawing.center_mark.align", json!({"marks": [marks[one]], "edge": edge}))
                }
                11 => ("drawing.center_line.edit", json!({"line": line, "overshoot_mm": length})),
                12 => ("drawing.center_circle.edit", json!({"circle": circle, "overshoot_mm": length})),
                13 => ("drawing.center_mark.remove", json!({"mark": marks[one]})),
                _ if s.undo.len() > undone_to => ("edit.undo", json!({})),
                _ => ("edit.redo", json!({})),
            };
            // Refused when there is nothing to do it to: a mark removed, nothing to redo.
            applied += usize::from(s.execute(command, &params).is_ok());
            let now = settled(&mut s, sheet);
            assert!(bytes(&now.scene) == bytes(&built(&s, sheet).scene), "run {start}, edit {step}: {command} {params}");
        }
    }
    assert!(applied > 80, "most of the 120 edits are made: {applied}");
}

/// A torus's straight outline lies along the rim where it runs into the face beside it, which a view
/// hiding tangent edges doesn't draw: a press there names that edge (#37684). A round head of radius 8
/// and height 10, its top filleted 1, in a front view at 2:1 round (100, 100): it spans x 84..116 and
/// y 90..110, the flat top's rim of radius 8 - 1 = 7 lies on y = 110 from x 86 to 114, and the
/// fillet's curved outline is a quarter circle of radius 2 about (114, 108) and about (86, 108).
#[test]
fn a_press_on_a_fillets_flat_outline_names_the_rim_under_it() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 10, "base": [0, 0, 0], "axis": "Z", "body_name": "Head"}));
    run(&mut s, "solid.fillet", json!({"edges": [[8, 0, 10]], "radius": 1}));
    run(&mut s, "drawing.create", json!({"name": "D"}));
    let at = json!({"sheet": "Sheet 1", "view": "front", "scale": "2:1", "position_mm": [100, 100]});
    run(&mut s, "drawing.view.base", at);
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let edges = s.model.state().body("Head").unwrap().mesh().edges.clone();
    for x in [95.0, 100.0, 108.0] {
        let line = line_under(&mut s, sheet, [x, 110.0], 0.5);
        assert_eq!(line["source"]["kind"], "edge", "{line}");
        let edge = edges.get(line["source"]["edge"].as_u64().unwrap() as usize).unwrap();
        assert!(edge.iter().all(|p| (p.z - 10.0).abs() < 1e-9), "the top rim: {line}");
    }
    // 45 degrees round each corner: 2 / sqrt(2) = 1.414214 from its centre each way.
    for x in [115.414214, 84.585786] {
        let line = line_under(&mut s, sheet, [x, 109.414214], 0.5);
        assert_eq!(line["source"]["kind"], "silhouette", "{line}");
    }
}

/// A view of another configuration is read from a copy that evaluates the design, which the
/// pointer moving over it must not make: the hover keeps the outline and the click names the rim.
/// The head is 12 high in that row, so at 2:1 round (100, 100) its flat top lies on y = 112.
#[test]
fn a_hover_over_another_rows_view_does_not_read_the_rim_under_its_outline() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "10 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": "L", "base": [0, 0, 0], "axis": "Z", "body_name": "Head"}));
    run(&mut s, "solid.fillet", json!({"edges": [[8, 0, 10]], "radius": 1}));
    run(&mut s, "config.configure", json!({"params": ["L"]}));
    let table = run(&mut s, "config.row", json!({"name": "Tall", "values": {"L": "12 mm"}}));
    let tall = table["rows"].as_array().and_then(|rows| rows.iter().find(|row| row["name"] == "Tall")).and_then(|row| row["id"].as_u64()).unwrap();
    run(&mut s, "drawing.create", json!({"name": "D"}));
    let at = json!({"sheet": "Sheet 1", "view": "front", "scale": "2:1", "position_mm": [100, 100], "configuration": tall});
    run(&mut s, "drawing.view.base", at);
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let point = Vec2::new(100.0, 112.0);
    let clicked = line_at(&mut s, sheet, point, 0.5).unwrap().unwrap();
    assert!(matches!(clicked.source, Source::Edge { .. }), "{:?}", clicked.source);
    let hovered = line_shown_at(&mut s, sheet, point, 0.5).unwrap().unwrap();
    assert!(matches!(hovered.source, Source::Silhouette { .. }), "{:?}", hovered.source);
    assert_eq!(hovered.path, clicked.path);
}
