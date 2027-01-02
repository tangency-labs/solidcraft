//! Dimension creation is an editable draft, accepted by the real focused value field.
use crate::scenario::Harness;
use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

fn line(end: [f64; 2]) -> Harness {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],end]})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    // Leave room around the measured shape while testing the draft itself. Separate Fit
    // tests exercise measured dock occlusion without changing the picking projection.
    h.app.cam.distance = 80.0;
    h.app.cam.target = cad_values::Vec3::new(end[0] * 0.5, end[1] * 0.5, 0.0);
    h.settle();
    h
}
fn place(h: &mut Harness, picks: &[[f64; 2]], at: [f64; 2]) {
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    for p in picks {
        h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
    }
    h.step(&json!({"click":{"world":[at[0],at[1],0]}})).unwrap();
    assert!(crate::dim_view::editing(), "placement opens an editor");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")));
}
fn type_value(h: &mut Harness, text: &str) {
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    if text.is_empty() {
        h.step(&json!({"key":"Backspace"})).unwrap();
    } else {
        h.step(&json!({"text":text})).unwrap();
    }
}

#[test]
fn dimension_editor_names_and_reference_picks_drive_new_and_existing_dimensions() {
    let mut h = line([20., 0.]);
    let source =
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap()["param"].as_str().unwrap().to_string();
    h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    h.settle();
    place(&mut h, &[[6., -10.]], [6., -16.]);
    let target = h.app.session.doc.next_d_name();
    assert!(h.widget(&format!("Dimension: {target}")).is_some(), "new dimension shows its actual parameter name");
    // Let the preceding placement clicks expire before starting a distinct double-click.
    h.frames(40);
    h.step(&json!({"click":{"dimension":source}})).unwrap();
    assert!(crate::dim_view::editing(), "reference click keeps the draft open");
    h.frames(40);
    h.step(&json!({"text":" / 2"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing(), "{}", h.call("ui.inspect", json!({})));
    assert_eq!(h.app.session.doc.param(&target).unwrap().expr, format!("{source} / 2"));
    h.app.tool = None;
    h.settle();
    crate::dim_view::edit_param(&h.app, &target);
    h.frames(5);
    assert!(h.widget(&format!("Dimension: {target}")).is_some());
    type_value(&mut h, "2 * ");
    h.frames(40);
    h.step(&json!({"click":{"dimension":source}})).unwrap();
    h.frames(40);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param(&target).unwrap().expr, format!("2 * {source}"));
    h.app.run("parameters.change", json!({"name":source,"expression":"15 mm"})).unwrap();
    assert!((h.app.session.doc.eval(&target, solidcraft_engine::doc::expr::Kind::Length).unwrap() - 30.).abs() < 1e-6);
    crate::dim_view::cancel();
}

#[test]
fn dimensioning_another_sketchs_curve_projects_it() {
    use solidcraft_engine::sketch::ConstraintKind;
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-10,-10],[-10,10]],"infer":false})).unwrap();
    h.app.finish_sketch();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    // Both sketches contain l1, at different places: the dimension measures the local
    // line against the projection of the foreign one, never the local l1 for both.
    h.app.run("sketch.line", json!({"points":[[20,20],[60,40]],"infer":false})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 120.0;
    h.app.cam.target = cad_values::Vec3::new(15.0, 10.0, 0.0);
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    // An off-midpoint line pick measures its angle to the next line. A midpoint pick
    // intentionally measures a point-to-line distance instead.
    h.step(&json!({"click":{"world":[30,25,0]}})).unwrap();
    let tool = h.app.tool.as_ref().unwrap();
    assert_eq!(tool.picks, vec!["l1"]);
    assert!(tool.point_picks.is_empty(), "the first pick is the line, not its midpoint");
    h.step(&json!({"click":{"world":[-10,0,0]}})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    assert_eq!(h.app.session.doc.sketch(sid).unwrap().links.len(), 1, "the foreign line is projected");
    assert!(crate::dim_view::editing(), "the two lines give a dimension draft: {:?}", h.app.status);
    type_value(&mut h, "70 deg");
    h.step(&json!({"key":"Enter"})).unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    let local = sk.curve_index("l1").unwrap();
    let projected = sk.link_curves(&sk.links[0].id)[0];
    assert_ne!(local, projected, "the foreign l1 has its own projected identity");
    let angle = sk.constraints.iter().find_map(|c| {
        let ConstraintKind::Angle { a, b, value, .. } = c.kind else { return None };
        ((a == local && b == projected) || (a == projected && b == local)).then_some(value)
    });
    assert!(angle.is_some_and(|value| (value.to_degrees() - 70.0).abs() < 1e-6), "the angle uses both lines: {:?}", h.app.status);
    crate::dim_view::cancel();
}

/// A click on a line's end instead of the line: the next click says what to do and lets go of the
/// point, so the line can be measured right after.
#[test]
fn one_point_alone_says_to_click_the_line_and_is_let_go() {
    let mut h = line([10.0, 0.0]);
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().picks.len(), 1, "the end point is picked");
    // (5, 6) is 6 mm above the line and 5 mm right of the y axis: empty space.
    h.step(&json!({"click":{"world":[5,6,0]}})).unwrap();
    assert!(!crate::dim_view::editing());
    assert!(h.app.tool.as_ref().is_some_and(|t| t.picks.is_empty()), "the tool stays on without the point");
    let (said, _, error) = h.app.status.clone().unwrap();
    assert!(error, "{said}");
    assert_eq!(said, tr!("sketch.dimension_one_point"));
    // 2 mm short of the line's middle and 3 mm from its start, so the click is on the line itself.
    h.step(&json!({"click":{"world":[3,0,0]}})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().picks, ["l1"], "the line alone is picked");
    assert!(crate::dim_view::editing(), "the line is measured");
    crate::dim_view::cancel();
}

/// A body's vertex picked alone is one point too: it gets the same words, and nothing of the body
/// is projected into the sketch for it.
#[test]
fn a_body_vertex_alone_is_let_go_with_the_same_words() {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0],"operation":"new"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 80.0;
    h.app.cam.target = cad_values::Vec3::new(10.0, 5.0, 0.0);
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    // The top corner farthest from the origin: 0 + 20 along x and y, 10 up. It is 20 mm from both
    // axes and carries nothing of the sketch.
    h.step(&json!({"click":{"world":[20,20,10]}})).unwrap();
    let picks = h.app.tool.as_ref().unwrap().picks.clone();
    assert!(matches!(picks.as_slice(), [pick] if pick.contains("\"vertex\"")), "the vertex is picked: {picks:?}");
    // (10, -10) is 10 mm in front of the box and 10 mm from both axes: empty space.
    h.step(&json!({"click":{"world":[10,-10,0]}})).unwrap();
    assert!(!crate::dim_view::editing());
    assert!(h.app.tool.as_ref().is_some_and(|t| t.picks.is_empty()), "the tool stays on without the vertex");
    assert_eq!(h.app.status.as_ref().map(|s| (s.0.as_str(), s.2)), Some((tr!("sketch.dimension_one_point"), true)));
    let sid = h.app.session.active_sketch.unwrap();
    assert!(h.app.session.doc.sketch(sid).unwrap().links.is_empty(), "nothing is projected");
    crate::dim_view::cancel();
}

/// Two dimensioned lines, editing `d2` with `typed` in its value field.
fn editing_d2(typed: &str) -> Harness {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l2"],"value":12,"text_at":[6,-16]})).unwrap();
    h.settle();
    crate::dim_view::edit_param(&h.app, "d2");
    h.frames(5);
    type_value(&mut h, typed);
    h
}

/// Click `d1`, check the editor stays focused, then apply and return d2's expression.
fn click_d1_and_apply(h: &mut Harness) -> String {
    h.step(&json!({"click":{"dimension":"d1"}})).unwrap();
    assert!(crate::dim_view::editing(), "a reference click keeps the editor open");
    h.frames(40);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")), "the value field keeps the keyboard");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing(), "{}", h.call("ui.inspect", json!({})));
    let expr = h.app.session.doc.param("d2").unwrap().expr.clone();
    crate::dim_view::cancel();
    expr
}

/// #9913, #11138: clicking a named driven dimension while another dimension's value is typed
/// inserts its read-only name, and the value follows what it measures.
#[test]
fn clicking_a_named_driven_dimension_inserts_its_name() {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l2"],"value":12,"text_at":[6,-16]})).unwrap();
    let r = h.app.run("sketch.dimension", json!({"entities":["l1.start","l1.end"],"driven":true,"name":"span","text_at":[10,20]})).unwrap();
    let driven = r["created"]["dimensions"][0].as_str().expect("the driven dimension's id").to_owned();
    h.settle();
    crate::dim_view::edit_param(&h.app, "d2");
    h.frames(5);
    type_value(&mut h, "( ) / 4");
    h.step(&json!({"key":"Home"})).unwrap();
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"dimension":driven}})).unwrap();
    assert!(crate::dim_view::editing(), "a reference click keeps the editor open");
    h.frames(40);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "( span) / 4");
    assert!((h.app.session.doc.eval("d2", solidcraft_engine::doc::expr::Kind::Length).unwrap() - 5.).abs() < 1e-6);
    crate::dim_view::cancel();
}

/// While a value is typed, a click on an unnamed driven dimension of the sketch asks for its name,
/// suggesting one from the sketch and what it measures; Enter gives it that name and the name goes
/// in. Before, the click did nothing and only the `sketch.toggle_driven` command could name it.
#[test]
fn clicking_an_unnamed_driven_dimension_asks_for_its_name_and_inserts_it() {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l2"],"value":12,"text_at":[6,-16]})).unwrap();
    let r = h.app.run("sketch.dimension", json!({"entities":["l1.start","l1.end"],"driven":true,"text_at":[10,20]})).unwrap();
    let driven = r["created"]["dimensions"][0].as_str().expect("the driven dimension's id").to_owned();
    let sketch = h.app.session.active_sketch.expect("the sketch being edited");
    let suggested = format!("{}_distance", h.app.session.doc.feature(sketch).unwrap().name.to_lowercase());
    let name_of =
        |h: &Harness| h.app.session.doc.sketch(sketch).unwrap().constraints.iter().find(|c| c.id == driven).and_then(|c| c.driven_param.clone());
    assert_eq!(name_of(&h), None, "made without a name");
    h.settle();
    crate::dim_view::edit_param(&h.app, "d2");
    h.frames(5);
    type_value(&mut h, "( ) / 4");
    h.step(&json!({"key":"Home"})).unwrap();
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"dimension":driven}})).unwrap();
    assert!(crate::dim_view::editing(), "a reference click keeps the editor open");
    h.frames(40);
    assert!(h.widget("Name the driven dimension").is_some(), "the click asks for a name");
    assert_eq!(name_of(&h), None, "nothing is named before the name is given");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert_eq!(name_of(&h).as_deref(), Some(suggested.as_str()), "{:?}", h.app.status);
    assert!(crate::dim_view::editing(), "the value stays open for more typing");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, format!("( {suggested}) / 4"));
    assert!((h.app.session.doc.eval("d2", solidcraft_engine::doc::expr::Kind::Length).unwrap() - 5.).abs() < 1e-6);
    crate::dim_view::cancel();
}

/// #28554: a driven dimension without a name offers Name Dimension in its right-click menu. It
/// opens the naming prompt with the suggested name, without a value being typed, and Enter gives
/// the dimension that name as one undo step. A named or a driving dimension has no such item.
#[test]
fn a_driven_dimension_is_named_from_its_right_click_menu() {
    use crate::context_menu::{Target, items, run_item};
    let mut h = line([20., 0.]);
    let r = h.app.run("sketch.dimension", json!({"entities":["l1.start","l1.end"],"driven":true,"text_at":[10,20]})).unwrap();
    let driven = r["created"]["dimensions"][0].as_str().expect("the driven dimension's id").to_owned();
    let sketch = h.app.session.active_sketch.expect("the sketch being edited");
    let suggested = format!("{}_distance", h.app.session.doc.feature(sketch).unwrap().name.to_lowercase());
    let name_of =
        |h: &Harness| h.app.session.doc.sketch(sketch).unwrap().constraints.iter().find(|c| c.id == driven).and_then(|c| c.driven_param.clone());
    h.settle();
    h.app.session.selection = vec![solidcraft_engine::Sel::SketchConstraint { id: driven.clone() }];
    let menu = items(&h.app, &Target::Viewport);
    let item = menu.iter().find(|i| i.id == "ui.nameDimension").expect("an unnamed driven dimension offers Name Dimension");
    assert_eq!(item.params, Some(json!({"constraint": driven})));
    run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
    h.frames(5);
    assert!(h.widget("Name the driven dimension").is_some(), "the item asks for a name");
    assert!(!crate::dim_view::editing(), "no value is opened for typing");
    assert_eq!(name_of(&h), None, "nothing is named before the name is given");
    // Esc closes the prompt and names nothing.
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    assert!(h.widget("Name the driven dimension").is_none());
    assert_eq!(name_of(&h), None);
    assert!(h.app.session.active_sketch.is_some(), "Esc closes the prompt, not the sketch");
    // Hiding the dimensions closes the prompt: it would wait unseen and keep clicks from the view.
    run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
    h.frames(5);
    assert!(h.widget("Name the driven dimension").is_some());
    h.app.run("sketch.options", json!({"show_dimensions": false})).unwrap();
    h.frames(3);
    assert!(h.widget("Name the driven dimension").is_none(), "hidden with the dimensions");
    h.app.run("sketch.options", json!({"show_dimensions": true})).unwrap();
    h.frames(3);
    assert!(h.widget("Name the driven dimension").is_none(), "and not back when they show again");
    // Enter takes the suggested name.
    run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
    h.frames(5);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert_eq!(name_of(&h).as_deref(), Some(suggested.as_str()), "{:?}", h.app.status);
    assert!(h.widget("Name the driven dimension").is_none(), "the prompt closes");
    assert!(h.app.session.doc.is_driven_param(&suggested), "the name is a read-only parameter other sketches can use");
    // Named now: the item is gone; a driving dimension never has it.
    h.app.session.selection = vec![solidcraft_engine::Sel::SketchConstraint { id: driven.clone() }];
    assert!(!items(&h.app, &Target::Viewport).iter().any(|i| i.id == "ui.nameDimension"), "a named dimension has its name");
    // One undo step takes the name away again.
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(name_of(&h), None, "naming is one undo step");
    crate::dim_view::cancel();
}

/// #35213: a value typed where a driven dimension's name is asked for (`38`, to set its size) was
/// refused as "not a valid parameter name". The prompt says that the dimension only measures and
/// which command makes it take a value; it stays open, and a name typed next is taken.
#[test]
fn a_value_typed_as_a_driven_dimensions_name_says_how_the_dimension_takes_one() {
    use crate::context_menu::{Target, items, run_item};
    let mut h = line([20., 0.]);
    let r = h.app.run("sketch.dimension", json!({"entities":["l1.start","l1.end"],"driven":true,"text_at":[10,20]})).unwrap();
    let driven = r["created"]["dimensions"][0].as_str().expect("the driven dimension's id").to_owned();
    let sketch = h.app.session.active_sketch.expect("the sketch being edited");
    let name_of =
        |h: &Harness| h.app.session.doc.sketch(sketch).unwrap().constraints.iter().find(|c| c.id == driven).and_then(|c| c.driven_param.clone());
    let told = |value: &str| {
        format!(
            "`{value}` is a value, not a name. A driven dimension only measures. To give it a value, first use Toggle Driven Dimension in its right-click menu."
        )
    };
    h.settle();
    // From the dimension's right-click menu.
    h.app.session.selection = vec![solidcraft_engine::Sel::SketchConstraint { id: driven.clone() }];
    let menu = items(&h.app, &Target::Viewport);
    let item = menu.iter().find(|i| i.id == "ui.nameDimension").expect("an unnamed driven dimension offers Name Dimension");
    run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
    h.frames(5);
    for value in ["38", "38 mm", "12.5"] {
        type_value(&mut h, value);
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
        assert!(h.widget(&told(value)).is_some(), "{value}: the prompt says what to do instead");
        assert_eq!(name_of(&h), None, "{value}: nothing is named");
    }
    // Text that is no value keeps the reason it had.
    type_value(&mut h, "2nd");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert!(h.widget(&told("2nd")).is_none());
    assert!(h.widget("Name the driven dimension").is_some(), "a refused name keeps the prompt");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    // From a click on the dimension while another value is typed.
    h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l2"],"value":12,"text_at":[6,-16]})).unwrap();
    let param =
        h.app.session.doc.sketch(sketch).unwrap().constraints.iter().find_map(|c| c.param.clone()).expect("the driving dimension's parameter");
    h.settle();
    crate::dim_view::edit_param(&h.app, &param);
    h.frames(5);
    type_value(&mut h, "2 * ");
    h.step(&json!({"click":{"dimension":driven}})).unwrap();
    h.frames(40);
    type_value(&mut h, "38");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert!(h.widget(&told("38")).is_some(), "the same prompt says the same");
    assert_eq!(name_of(&h), None);
    type_value(&mut h, "span");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert_eq!(name_of(&h).as_deref(), Some("span"), "a name typed next is taken: {:?}", h.app.status);
    crate::dim_view::cancel();
}

/// A new dimension's value keeps what was typed when a driven dimension is named from it: the
/// naming changes the design the draft was made on, and the draft was dropped with its value.
/// Esc in the prompt goes back to the value and names nothing.
#[test]
fn naming_a_driven_dimension_keeps_the_new_dimension_being_typed() {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    let r = h.app.run("sketch.dimension", json!({"entities":["l1.start","l1.end"],"driven":true,"text_at":[10,20]})).unwrap();
    let driven = r["created"]["dimensions"][0].as_str().expect("the driven dimension's id").to_owned();
    let sketch = h.app.session.active_sketch.expect("the sketch being edited");
    let name_of =
        |h: &Harness| h.app.session.doc.sketch(sketch).unwrap().constraints.iter().find(|c| c.id == driven).and_then(|c| c.driven_param.clone());
    h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    h.settle();
    place(&mut h, &[[6., -10.]], [6., -16.]);
    let target = h.app.session.doc.next_d_name();
    type_value(&mut h, "2 * ");
    h.frames(40);
    h.step(&json!({"click":{"dimension":driven}})).unwrap();
    h.frames(40);
    assert!(h.widget("Name the driven dimension").is_some(), "the click asks for a name");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    assert!(crate::dim_view::editing(), "Esc in the prompt keeps the value: {:?}", h.app.status);
    assert!(h.widget("Name the driven dimension").is_none(), "Esc closes the prompt");
    assert_eq!(name_of(&h), None, "Esc names nothing");
    h.frames(40);
    h.step(&json!({"click":{"dimension":driven}})).unwrap();
    h.frames(40);
    type_value(&mut h, "span");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert_eq!(name_of(&h).as_deref(), Some("span"), "{:?}", h.app.status);
    assert!(crate::dim_view::editing(), "the new dimension's value is still open: {:?}", h.app.status);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.param(&target).unwrap().expr, "2 * span");
    assert!((h.app.session.doc.eval(&target, solidcraft_engine::doc::expr::Kind::Length).unwrap() - 40.).abs() < 1e-6);
    crate::dim_view::cancel();
}

/// Straight after the pick, while the new dimension's text still follows the pointer, a click on
/// an unnamed driven dimension opens the prompt beside it. The text stays put while it is open,
/// so the pointer can reach OK, and the click on OK names the dimension instead of placing the
/// text.
#[test]
fn the_name_prompt_stays_put_while_the_new_dimension_follows_the_pointer() {
    let mut h = sketch_with(
        &[
            ("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false})),
            ("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})),
            ("sketch.dimension", json!({"entities":["l1.start","l1.end"],"driven":true,"text_at":[10,20]})),
            ("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})),
        ],
        [6., 2.],
    );
    let sketch = h.app.session.active_sketch.expect("the sketch being edited");
    let driven = h.app.session.doc.sketch(sketch).unwrap().constraints.iter().find(|c| c.driven).map(|c| c.id.clone()).unwrap();
    let suggested = format!("{}_distance", h.app.session.doc.feature(sketch).unwrap().name.to_lowercase());
    let target = h.app.session.doc.next_d_name();
    h.step(&json!({"click":{"world":[6,-10,0]}})).unwrap();
    assert_live(&h);
    h.step(&json!({"click":{"dimension":driven}})).unwrap();
    h.frames(40);
    assert!(h.widget("Name the driven dimension").is_some(), "the click asks for a name");
    let prompt = h.widget("Name the driven dimension").unwrap();
    h.step(&json!({"move":{"world":[30,-30,0]}})).unwrap();
    h.frames(3);
    assert_eq!(h.widget("Name the driven dimension"), Some(prompt), "the prompt stays where it opened");
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(3);
    let named = h.app.session.doc.sketch(sketch).unwrap().constraints.iter().find(|c| c.id == driven).and_then(|c| c.driven_param.clone());
    assert_eq!(named.as_deref(), Some(suggested.as_str()), "OK names it: {:?}", h.app.status);
    assert!(crate::dim_view::editing(), "the new dimension's value is still open");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.param(&target).unwrap().expr, suggested);
    crate::dim_view::cancel();
}

#[test]
fn clicking_another_dimension_appends_its_name_to_the_typed_text() {
    for (typed, expected) in [("2 * ", "2 * d1"), ("10 + ", "10 + d1")] {
        let mut h = editing_d2(typed);
        assert_eq!(click_d1_and_apply(&mut h), expected, "typed {typed:?}");
    }
}

#[test]
fn clicking_another_dimension_replaces_a_lone_value() {
    for typed in ["10", "10 mm", "-3.5"] {
        let mut h = editing_d2(typed);
        assert_eq!(click_d1_and_apply(&mut h), "d1", "typed {typed:?}");
    }
    // The cursor inside the number does not matter: the whole value goes.
    let mut h = editing_d2("125");
    h.step(&json!({"key":"Home"})).unwrap();
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    assert_eq!(click_d1_and_apply(&mut h), "d1");
}

#[test]
fn clicking_another_dimension_lets_typing_continue_after_its_name() {
    let mut h = editing_d2("2 * ");
    h.step(&json!({"click":{"dimension":"d1"}})).unwrap();
    h.frames(40);
    h.step(&json!({"text":" + 1"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "2 * d1 + 1");
    crate::dim_view::cancel();
}

#[test]
fn clicking_another_dimension_inserts_its_name_at_the_cursor() {
    let mut h = editing_d2("( ) / 2");
    h.step(&json!({"key":"Home"})).unwrap();
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    assert_eq!(click_d1_and_apply(&mut h), "( d1) / 2");
}

#[test]
fn clicking_another_dimension_replaces_the_selected_text() {
    let mut h = editing_d2("5 + 7");
    h.step(&json!({"key":"ArrowLeft","shift":true})).unwrap();
    assert_eq!(click_d1_and_apply(&mut h), "5 + d1");
}

/// Whether the open editor is the one for dimension parameter `param`.
fn is_editing(h: &Harness, param: &str) -> bool {
    crate::dim_view::editing() && h.widget(&format!("Dimension: {param}")).is_some()
}

#[test]
fn a_single_click_waits_out_the_double_click_window_before_inserting() {
    let mut h = editing_d2("2 * ");
    h.frames(40);
    h.step(&json!({"click":{"dimension":"d1"}})).unwrap();
    // Not yet: a second click would open d1 instead.
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "12", "an unfinished `2 * ` does not apply, so the box is open and untouched");
    assert!(is_editing(&h, "d2"), "{}", h.call("ui.inspect", json!({})));
    h.frames(40);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "2 * d1", "the name went in after the delay");
    crate::dim_view::cancel();
}

#[test]
fn double_clicking_another_dimension_opens_it_and_inserts_nothing() {
    let mut h = editing_d2("8");
    h.frames(40);
    h.step(&json!({"click":{"dimension":"d1"},"double":true})).unwrap();
    h.frames(40);
    assert!(is_editing(&h, "d1"), "d1 is open: {}", h.call("ui.inspect", json!({})));
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "8", "the edit of d2 was applied, with no name in it");
    type_value(&mut h, "30");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.doc.param("d1").unwrap().expr, "30", "d1's value was selected, so typing replaced it");
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "8");
    crate::dim_view::cancel();
}

#[test]
fn double_clicking_leaves_the_original_box_without_a_name_when_it_does_not_apply() {
    let mut h = editing_d2("not a value (");
    h.frames(40);
    h.step(&json!({"click":{"dimension":"d1"},"double":true})).unwrap();
    h.frames(40);
    assert!(is_editing(&h, "d2") && !is_editing(&h, "d1"), "an invalid value blocks the switch: {}", h.call("ui.inspect", json!({})));
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "12", "nothing was applied");
    assert!(h.app.status.is_some(), "the error shows");
    // The box still holds what was typed: no name was inserted.
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"7"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "7");
    crate::dim_view::cancel();
}

/// Automatic placement as the tool's user expects it (#29994): after the pick the value is
/// placed by itself and its box has the keyboard, whatever the pointer does next; a value typed
/// then is the dimension's, and Enter with nothing typed keeps the measured one. The spot does
/// not follow the pointer as a manual one does.
#[test]
fn automatic_placement_takes_a_typed_value_or_keeps_the_measured_one() {
    for (typed, expected) in [(Some("30"), 30.0), (None, 25.0)] {
        crate::dim_view::set_auto_place(true);
        let mut h = line([25., 0.]);
        let dims = dimension_count(&h);
        h.step(&json!({"key":"D"})).unwrap();
        h.step(&json!({"click":{"world":[12.5,0,0]}})).unwrap();
        for w in [[5.0, 6.0], [20.0, -7.0], [12.0, 4.0]] {
            h.step(&json!({"move":{"world":[w[0], w[1], 0.0]}})).unwrap();
            h.frames(2);
        }
        assert!(crate::dim_view::editing(), "the value stays open while the pointer moves");
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")), "and has the keyboard");
        if let Some(text) = typed {
            keys(&mut h, text);
        }
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
        assert_eq!(added(&h, dims).len(), 1, "{typed:?}: one dimension");
        let value = h.app.session.doc.eval("d1", solidcraft_engine::doc::expr::Kind::Length).unwrap();
        assert!((value - expected).abs() < 1e-9, "{typed:?}: {value}");
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.dimension"), "the tool stays on");
        crate::dim_view::cancel();
    }
    crate::dim_view::set_auto_place(false);
}

/// #26661: with Values in the middle on, a new length's value goes halfway along its dimension
/// line, at the pointer's distance, whether Enter or a click places it; an angle's goes on its
/// bisector. Off, both stay at the pointer, and a value dragged afterwards is never moved back.
#[test]
fn values_in_the_middle_centres_new_dimensions_only() {
    for centred in [true, false] {
        for click in [true, false] {
            let mut h = line([25., 0.]);
            h.app.preferences.dimension_values_centred = centred;
            h.step(&json!({"key":"D"})).unwrap();
            h.step(&json!({"click":{"world":[12.5,0,0]}})).unwrap();
            h.step(&json!({"move":{"world":[20.0, 6.0, 0.0]}})).unwrap();
            h.frames(2);
            if click {
                h.frames(40);
                h.step(&json!({"click":{"world":[21.0, 9.0, 0.0]}})).unwrap();
            }
            h.step(&json!({"key":"Enter"})).unwrap();
            h.frames(3);
            let text = added(&h, 0)[0].text.unwrap();
            let (along, out) = if click { (8.5, 9.0) } else { (7.5, 6.0) };
            let along = if centred { 0.0 } else { along };
            assert!((text.x - along).abs() < 0.1 && (text.y - out).abs() < 0.1, "centred {centred}, click {click}: {text:?}");
            // Moved by hand it stays there, the option on or not.
            h.app.run("sketch.dimension_text", json!({"dimension":"d1","at":[16.0, 5.0]})).unwrap();
            h.frames(3);
            assert!((added(&h, 0)[0].text.unwrap().x - 3.5).abs() < 1e-6);
            crate::dim_view::cancel();
        }
        // One that only measures has no value to accept: the click adds it, where it is centred too.
        let mut h = line([25., 0.]);
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":25,"text_at":[12.5,-8]})).unwrap();
        h.app.preferences.dimension_values_centred = centred;
        h.settle();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        for at in [[0.0, 0.0], [25.0, 0.0], [20.0, 9.0]] {
            h.step(&json!({"click":{"world":[at[0], at[1], 0]}})).unwrap();
        }
        h.frames(3);
        let made = added(&h, 1);
        let text = made[0].text.unwrap();
        let along = if centred { 0.0 } else { 7.5 };
        assert!(made[0].driven && (text.x - along).abs() < 0.1 && (text.y - 9.0).abs() < 0.1, "centred {centred}: {text:?}");
        crate::dim_view::cancel();
        // An ellipse's half-axis has a middle; with Draw ellipses with their axes off it is drawn
        // as a radius, which has none, so a click adds the value at the pointer, where it showed.
        for axes in [true, false] {
            let mut h = line([25., 0.]);
            h.app.preferences.dimension_values_centred = centred;
            h.app.preferences.ellipse_axes = axes;
            h.app.run("sketch.ellipse", json!({"center":[12,0],"major":[22,0],"minor_radius":8,"axes":false})).unwrap();
            h.app.run("sketch.dimension", json!({"entities":["l1"],"value":25,"text_at":[12.5,-12]})).unwrap();
            for (axis, y) in [("minor", -16), ("major", -20)] {
                h.app.run("sketch.dimension", json!({"entities":["e1"],"type":axis,"text_at":[12,y]})).unwrap();
            }
            h.settle();
            h.step(&json!({"start":"sketch.dimension"})).unwrap();
            h.step(&json!({"click":{"world":[12.0 + 50f64.sqrt(), 32f64.sqrt(), 0]}})).unwrap();
            h.step(&json!({"move":{"world":[28.0, 1.5, 0]}})).unwrap();
            h.frames(40);
            h.step(&json!({"click":{"world":[29.0, 2.0, 0]}})).unwrap();
            h.frames(3);
            let made = added(&h, 3);
            let text = made[0].text.unwrap();
            let expected = if centred && axes { [17.0, 4.0] } else { [17.0, 2.0] };
            assert!(made[0].driven, "{made:?}");
            assert!((text.x - expected[0]).abs() < 0.1 && (text.y - expected[1]).abs() < 0.1, "centred {centred}, axes {axes}: {text:?}");
            crate::dim_view::cancel();
        }
        let mut h = line([25., 0.]);
        h.app.run("sketch.line", json!({"points":[[0,0],[0,25]]})).unwrap();
        h.app.cam.target = cad_values::Vec3::new(12.0, 12.0, 0.0);
        h.app.preferences.dimension_values_centred = centred;
        h.settle();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        for at in [[15.0, 0.0], [0.0, 15.0]] {
            h.step(&json!({"click":{"world":[at[0], at[1], 0]}})).unwrap();
        }
        h.step(&json!({"move":{"world":[16.0, 6.0, 0.0]}})).unwrap();
        h.frames(2);
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
        let text = added(&h, 0).first().and_then(|c| c.text).unwrap();
        // On the bisector at the pointer's distance, or at the pointer.
        let expected = if centred { [146f64.sqrt(); 2] } else { [16.0, 6.0] };
        assert!((text.x - expected[0]).abs() < 0.2 && (text.y - expected[1]).abs() < 0.2, "centred {centred}: {text:?}");
        crate::dim_view::cancel();
    }
}

/// With the Dimension tool on, one click on an existing dimension edits its value, as a
/// double-click does without a tool. The tool stays on, and geometry still starts a new one.
#[test]
fn dimension_tool_click_on_an_existing_dimension_edits_its_value() {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    let created = h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    let second = created["created"]["curves"][0].as_str().unwrap().to_string();
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.step(&json!({"click":{"dimension":"d1"}})).unwrap();
    assert!(crate::dim_view::editing(), "a click on the dimension opens its value");
    h.frames(5);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")), "the value field takes the keyboard");
    type_value(&mut h, "25");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing(), "{}", h.call("ui.inspect", json!({})));
    assert!((h.app.session.doc.eval("d1", solidcraft_engine::doc::expr::Kind::Length).unwrap() - 25.).abs() < 1e-6);
    assert_eq!(h.app.session.doc.next_d_name(), "d2", "no new dimension was made");
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.dimension"), "the tool stays on");
    // A click on geometry still picks it for a new dimension.
    h.frames(40);
    h.step(&json!({"click":{"world":[6,-10,0]}})).unwrap();
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.clone()), Some(vec![second]));
    crate::dim_view::cancel();
}

/// #31535: an existing dimension's value box, emptied and taken with Enter or by clicking away,
/// means "not typed", as an emptied field does in the draw tools and the Parameters window
/// (#28157). It sent the empty text to `parameters.change`, which refused it ("expression: empty
/// expression"). The box closes, the value stays as it was, no error shows and nothing is
/// recorded for undo.
#[test]
fn an_emptied_dimension_value_box_leaves_the_value_as_it_was() {
    for enter in [true, false] {
        let mut h = line([20., 0.]);
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
        h.settle();
        let undo = h.app.session.undo.len();
        let before = h.app.session.doc.param("d1").unwrap().expr.clone();
        h.app.status = None;
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"dimension":"d1"}})).unwrap();
        assert!(crate::dim_view::editing(), "a click on the dimension opens its value");
        h.frames(5);
        type_value(&mut h, "");
        if enter {
            h.step(&json!({"key":"Enter"})).unwrap();
        } else {
            h.frames(40);
            h.step(&json!({"click":{"world":[30,30,0]}})).unwrap();
        }
        h.frames(3);
        assert!(!crate::dim_view::editing(), "enter {enter}: the box stays open: {:?}", h.app.status);
        assert!(h.app.status.as_ref().is_none_or(|s| !s.2), "enter {enter}: an error shows: {:?}", h.app.status);
        assert_eq!(h.app.session.doc.param("d1").unwrap().expr, before, "enter {enter}");
        assert_eq!(h.app.session.undo.len(), undo, "enter {enter}: a change was recorded");
        crate::dim_view::cancel();
    }
}

/// With dimensions off in the selection filter, the Dimension tool leaves them alone.
#[test]
fn dimension_tool_click_respects_the_selection_filter() {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    h.app.ui.pick_off.push("dimensions".into());
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.step(&json!({"click":{"dimension":"d1"}})).unwrap();
    assert!(!crate::dim_view::editing(), "a filtered-out dimension opened for editing");
    crate::dim_view::cancel();
}

/// A line l1 with dimension d1 at [10, 8], a second line below it, and the Dimension tool on.
fn dimension_tool_beside_d1() -> (Harness, String) {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    let created = h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    let second = created["created"]["curves"][0].as_str().unwrap().to_string();
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.frames(5);
    (h, second)
}

/// Drags d1's value by (40, -30) screen points; returns where its value is drawn before and after.
fn drag_d1(h: &mut Harness) -> ([f64; 2], [f64; 2]) {
    drag_value(h, "d1")
}

/// Drags the value of dimension `name` by (40, -30) screen points; returns where it is drawn
/// before and after.
fn drag_value(h: &mut Harness, name: &str) -> ([f64; 2], [f64; 2]) {
    let from = h.at(&json!({ "dimension": name })).unwrap();
    h.step(&json!({"drag":[from, [from[0] + 40.0, from[1] - 30.0]], "steps": 6})).unwrap();
    h.frames(5);
    (from, h.at(&json!({ "dimension": name })).unwrap())
}

/// #29997 review: a value drag captured over several frames, whose release opens a frame in
/// which the view has also been panned and a second value is pressed, dragged and released,
/// ends at its own release, and the second value moves with its own drag. The pan moves both
/// values on screen; on the old code the early ending was skipped for a moved view, the batched
/// gestures waited for the captured drag, and the second drag was lost: d2 stayed put.
#[test]
fn a_second_value_drag_batched_after_a_captured_one_moves_after_a_pan() {
    // dimension_tool_beside_d1's scene, with the second line dimensioned too (d2)
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    let created = h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    let second = created["created"]["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.dimension", json!({"entities":[second],"value":12,"text_at":[6,-18]})).unwrap();
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.frames(5);
    let a0 = h.at(&json!({"dimension": "d1"})).unwrap();
    let b0 = h.at(&json!({"dimension": "d2"})).unwrap();
    // the screen shift of a 5 mm pan along x, from two sketch points 5 mm apart (top view)
    let s0 = screen(&mut h, [0.0, 0.0]);
    let s5 = screen(&mut h, [5.0, 0.0]);
    let shift = s0 - s5;
    assert!(shift.x.abs() > 2.0 && shift.y.abs() < 0.5, "a pan along x moves the sketch sideways: {shift:?}");
    let p = |at: [f64; 2], dx: f32, dy: f32| egui::pos2(at[0] as f32 + dx, at[1] as f32 + dy);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(a0, 0.0, 0.0))]);
    h.frame_with(vec![primary(p(a0, 0.0, 0.0), true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(a0, 0.0, -6.0 * k as f32))]);
    }
    assert!(crate::dim_view::dragging(), "d1's drag is under way");
    // the pan, then one frame: d1's release where the pointer stood, and d2's whole drag
    h.app.cam.target.x += 5.0;
    let a_release = p(a0, 0.0, -24.0);
    let b_from = p(b0, shift.x, shift.y);
    let b_to = b_from + egui::vec2(40.0, 0.0);
    h.frame_with(vec![
        primary(a_release, false),
        egui::Event::PointerMoved(b_from),
        primary(b_from, true),
        egui::Event::PointerMoved(b_to),
        primary(b_to, false),
    ]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "no drag is under way");
    let a1 = h.at(&json!({"dimension": "d1"})).unwrap();
    let b1 = h.at(&json!({"dimension": "d2"})).unwrap();
    // released where the pointer stood at d1's last step: d1 keeps its place in the sketch, so
    // on screen it moves with the pan
    let a_kept = a_release + shift;
    assert!(
        (a1[0] - f64::from(a_kept.x)).abs() < 3.0 && (a1[1] - f64::from(a_kept.y)).abs() < 3.0,
        "d1 ends at its release, panned: {a1:?}, released at {a_release:?}, panned by {shift:?}"
    );
    assert!(
        (b1[0] - f64::from(b_to.x)).abs() < 3.0 && (b1[1] - f64::from(b_to.y)).abs() < 3.0,
        "d2 moved with its own drag: {b1:?}, from {b_from:?} to {b_to:?}"
    );
}

/// #29997 review: two whole value drags batched in one frame, with no press held when it
/// began (press d1, move 40, release, press d2, move 40, release), move both values, as the same
/// drags in separate frames do. On the old code only the frame's last press was matched to a
/// release: d2 moved and d1 stayed put.
#[test]
fn two_whole_value_drags_in_one_frame_move_both_values() {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    let created = h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    let second = created["created"]["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.dimension", json!({"entities":[second],"value":12,"text_at":[6,-18]})).unwrap();
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.frames(5);
    let a0 = h.at(&json!({"dimension": "d1"})).unwrap();
    let b0 = h.at(&json!({"dimension": "d2"})).unwrap();
    let p = |at: [f64; 2], dx: f32| egui::pos2(at[0] as f32 + dx, at[1] as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(a0, 0.0))]);
    h.frame_with(vec![
        primary(p(a0, 0.0), true),
        egui::Event::PointerMoved(p(a0, 40.0)),
        primary(p(a0, 40.0), false),
        egui::Event::PointerMoved(p(b0, 0.0)),
        primary(p(b0, 0.0), true),
        egui::Event::PointerMoved(p(b0, 40.0)),
        primary(p(b0, 40.0), false),
    ]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "no drag is under way");
    let a1 = h.at(&json!({"dimension": "d1"})).unwrap();
    let b1 = h.at(&json!({"dimension": "d2"})).unwrap();
    assert!((a1[0] - a0[0] - 40.0).abs() < 3.0 && (a1[1] - a0[1]).abs() < 3.0, "d1 moved with its drag: {a0:?} -> {a1:?}");
    assert!((b1[0] - b0[0] - 40.0).abs() < 3.0 && (b1[1] - b0[1]).abs() < 3.0, "d2 moved with its drag: {b0:?} -> {b1:?}");
}

/// #29997 review: a value pressed, held a frame, then in one frame moved 40 to the right,
/// released, pressed again where it now is and moved 40 more, ends 80 to the right, as when a
/// frame is drawn between the two drags. On the old code the second press was matched against
/// where the value had been before the first move, missed it, and the value stopped at 40.
#[test]
fn a_value_dragged_again_in_the_frame_it_was_dropped_moves_again() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64| egui::pos2((from[0] + dx) as f32, from[1] as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0))]);
    h.frame_with(vec![primary(p(0.0), true)]);
    h.frame_with(vec![]);
    h.frame_with(vec![
        egui::Event::PointerMoved(p(40.0)),
        primary(p(40.0), false),
        primary(p(40.0), true),
        egui::Event::PointerMoved(p(80.0)),
        primary(p(80.0), false),
    ]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "no drag is under way");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 80.0).abs() < 3.0 && (to[1] - from[1]).abs() < 3.0, "both drags moved the value: {from:?} -> {to:?}");
}

/// #29994: with the Dimension tool on and no new dimension under way, a drag on an existing
/// dimension's value moves it, as with no tool active: one undo step, the tool stays on, and the
/// release neither opens the value nor starts a dimension where it was let go (#2448's moved
/// click). On the old code the value stays put: in a tool, the viewport started no value drag.
#[test]
fn dimension_tool_drag_moves_an_existing_value_and_keeps_the_tool() {
    let (mut h, _) = dimension_tool_beside_d1();
    let undo = h.app.session.undo.len();
    let (from, to) = drag_d1(&mut h);
    assert!((to[0] - from[0] - 40.0).abs() < 3.0 && (to[1] - from[1] + 30.0).abs() < 3.0, "the value follows the drag: {from:?} -> {to:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.dimension"), "the tool stays on");
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.len()), Some(0), "the release picked nothing");
    assert!(!crate::dim_view::editing(), "the release did not open the value");
    assert_eq!(h.app.session.doc.next_d_name(), "d2", "no new dimension was made");
    // A click on the value still edits it, and geometry still starts a new dimension.
    h.frames(40);
    h.step(&json!({"click":{"dimension":"d1"}})).unwrap();
    assert!(crate::dim_view::editing(), "a click on the moved value opens it");
    crate::dim_view::cancel();
}

/// bherbruck's review of #29997: with two Model tiles side by side, a value drag in the tile
/// that edits the sketch follows the pointer in that tile's camera, and while Primary still holds
/// the value the pointer may cross the other tile: that tile neither takes the value nor ends the
/// drag. The drag state is kept per window and per tile (`value_drag_in`), which the single-view
/// tests do not reach. (Only the tile that edits the sketch runs the Dimension tool: the other
/// shows the sketch, with its values, and starts no value drag of its own.)
#[test]
fn a_value_drag_in_one_of_two_model_tiles_follows_that_tile_across_the_other() {
    let (mut h, _) = dimension_tool_beside_d1();
    // Two Model views side by side, as the Layout menu arranges them (the second a copy of the
    // first's angle, the default fill).
    assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
    h.frames(10);
    assert!(crate::view_tiles::shown(&h.app), "two Model tiles");
    let mut shown = crate::dim_view::text_in_tiles("d1");
    shown.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    assert_eq!(shown.len(), 2, "d1 is drawn in each tile: {shown:?}");
    let (left, right) = (shown[0].1, shown[1].1);
    let undo = h.app.session.undo.len();
    let to = left + egui::vec2(40.0, -30.0);
    let in_right = right + egui::vec2(0.0, 40.0);
    // Held, the pointer crosses into the right tile and comes back: the right tile neither takes
    // the value nor ends the drag; the value ends where Primary is released in the left tile.
    h.step(&json!({"drag":[[left.x, left.y], [in_right.x, in_right.y], [to.x, to.y]], "steps": 6})).unwrap();
    h.frames(5);
    let after = crate::dim_view::text_in_tiles("d1");
    let moved = after.iter().find(|(tile, _)| *tile == shown[0].0).map(|(_, p)| *p).unwrap();
    assert!((moved - to).length() < 3.0, "the value follows the pointer in the left tile: {left:?} -> {moved:?}, released at {to:?}");
    // The offset is stored in sketch units, so the other tile, with the same camera, shows the
    // value moved by the same amount.
    let other = after.iter().find(|(tile, _)| *tile == shown[1].0).map(|(_, p)| *p).unwrap();
    assert!((other - right - (moved - left)).length() < 3.0, "the other tile shows the same move: {right:?} -> {other:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
    assert_eq!(h.app.session.doc.next_d_name(), "d2", "no new dimension was made");
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.dimension"), "the tool stays on");
    crate::dim_view::cancel();
}

/// bherbruck's review of #29997: a value drag and an automatic spot store the same text offset
/// in sketch units at pixels_per_point 2.0 as at 1.0. The drag is in screen points and the
/// placement scores spots in points, while the press memory and the renderer work in pixels:
/// a conversion that mixed the two would store twice (or half) the offset at 2.0.
#[test]
fn a_value_drag_and_an_automatic_spot_store_the_same_offset_at_twice_the_display_scale() {
    let mut dragged = Vec::new();
    let mut placed = Vec::new();
    for scale in [1.0_f32, 2.0] {
        let (mut h, _) = dimension_tool_beside_d1();
        h.ctx.set_pixels_per_point(scale);
        h.frames(5);
        drag_d1(&mut h);
        dragged.push(added(&h, 0)[0].text);
        crate::dim_view::cancel();

        crate::dim_view::set_auto_place(true);
        let mut h = line([25., 0.]);
        h.ctx.set_pixels_per_point(scale);
        h.frames(5);
        let dims = dimension_count(&h);
        h.step(&json!({"key":"D"})).unwrap();
        h.step(&json!({"click":{"world":[12.5,0,0]}})).unwrap();
        h.step(&json!({"move":{"world":[12.0, 4.0, 0.0]}})).unwrap();
        h.frames(2);
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
        placed.push(added(&h, dims).first().and_then(|c| c.text));
        crate::dim_view::cancel();
        crate::dim_view::set_auto_place(false);
    }
    for (what, got) in [("drag", &dragged), ("automatic spot", &placed)] {
        let (Some(a), Some(b)) = (got[0], got[1]) else { panic!("{what}: an offset is stored at both scales: {got:?}") };
        assert!((a - b).length() < 1e-6, "{what}: the same offset in sketch units at 1.0 and 2.0: {a:?} vs {b:?}");
    }
}

/// #29997 review: a Middle click during a value drag (to navigate) does not end it. egui ends
/// its drag on any button's release, so on the old code the value stopped at the Middle click
/// and the rest of the Primary drag moved nothing; the drag now ends only when Primary is let go.
#[test]
fn a_middle_click_during_a_value_drag_does_not_end_it() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let button = |at: egui::Pos2, button: egui::PointerButton, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![button(p(0.0, 0.0), egui::PointerButton::Primary, true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(5.0 * f64::from(k), 0.0))]);
    }
    assert!(crate::dim_view::dragging(), "the value drag is under way");
    h.frame_with(vec![button(p(20.0, 0.0), egui::PointerButton::Middle, true)]);
    h.frame_with(vec![button(p(20.0, 0.0), egui::PointerButton::Middle, false)]);
    assert!(crate::dim_view::dragging(), "a Middle click leaves the drag under way while Primary is held");
    for k in 5..=8 {
        h.frame_with(vec![egui::Event::PointerMoved(p(5.0 * f64::from(k), 0.0))]);
    }
    h.frame_with(vec![button(p(40.0, 0.0), egui::PointerButton::Primary, false)]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "Primary's release ends it");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 40.0).abs() < 3.0, "the value follows the whole drag: {from:?} -> {to:?}");
}

/// #29997 review: the value stays where Primary was released when the same frame then moves the
/// pointer on. egui's pointer ends the frame at the later motion, and the release frame's step
/// read it: on the old code the value landed 30 px past the release.
#[test]
fn a_value_drag_ends_where_primary_was_released() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![primary(p(0.0, 0.0), true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(5.0 * f64::from(k), 0.0))]);
    }
    assert!(crate::dim_view::dragging(), "the value drag is under way");
    h.frame_with(vec![egui::Event::PointerMoved(p(40.0, 0.0)), primary(p(40.0, 0.0), false), egui::Event::PointerMoved(p(70.0, 0.0))]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "the release ends it");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 40.0).abs() < 3.0, "the value stays at the release, not the later motion: {from:?} -> {to:?}");
}

/// #29997 review: a value drag whose motion past a click's reach arrives in the same frame as
/// the release still moves the value. egui reports no drag for it (its drag needs Primary down,
/// and the release clears the press origin): on the old code the value stayed put and the
/// release was a click.
#[test]
fn a_value_drag_moved_and_released_in_one_frame_moves_the_value() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![primary(p(0.0, 0.0), true)]);
    h.frame_with(vec![egui::Event::PointerMoved(p(40.0, 0.0)), primary(p(40.0, 0.0), false)]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "the release ends it");
    assert!(!crate::dim_view::editing(), "the release is not a click on the value");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 40.0).abs() < 3.0, "the value moved to the release: {from:?} -> {to:?}");
}

/// #29997 review: a value drag that comes back to its start and is let go, followed with no
/// idle frame by a whole click elsewhere (press and release in one frame), leaves the value
/// where it was. egui keeps no press origin for a click batched in one frame, so the press
/// remembered from the drag stayed and the click's release moved the value towards the click.
#[test]
fn a_click_batched_after_a_value_drag_does_not_move_the_value() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![primary(p(0.0, 0.0), true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(10.0 * f64::from(k), 0.0))]);
    }
    assert!(crate::dim_view::dragging(), "the value drag is under way");
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0)), primary(p(0.0, 0.0), false)]);
    let far = p(0.0, 120.0);
    h.frame_with(vec![egui::Event::PointerMoved(far), primary(far, true), primary(far, false)]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "no drag is under way");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!(
        (to[0] - from[0]).abs() < 3.0 && (to[1] - from[1]).abs() < 3.0,
        "the value stays where the drag let it go, not towards the later click: {from:?} -> {to:?}"
    );
}

/// #29997 review: a value drag released in the same frame as a new Primary press elsewhere ends
/// at the release; the new press, held and moved, does not carry the value on.
#[test]
fn a_press_batched_with_a_value_drag_release_does_not_carry_the_value_on() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![primary(p(0.0, 0.0), true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(10.0 * f64::from(k), 0.0))]);
    }
    assert!(crate::dim_view::dragging(), "the value drag is under way");
    let next = p(40.0, 120.0);
    h.frame_with(vec![primary(p(40.0, 0.0), false), egui::Event::PointerMoved(next), primary(next, true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(40.0 + 10.0 * f64::from(k), 120.0))]);
    }
    h.frame_with(vec![primary(p(80.0, 120.0), false)]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "no drag is under way");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 40.0).abs() < 3.0 && (to[1] - from[1]).abs() < 3.0, "the value stays at the first release: {from:?} -> {to:?}");
}

/// #29997 review: a value drag released in the same frame as a fresh press on the value, held
/// and moved, moves the value again. egui clears the canvas's "pressed on" flag on the release,
/// though the new press is held: on the old code the new press counted as begun off the canvas
/// and the value stayed at the first release.
#[test]
fn a_value_pressed_again_in_the_frame_of_its_release_drags_again() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![primary(p(0.0, 0.0), true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(10.0 * f64::from(k), 0.0))]);
    }
    h.frame_with(vec![primary(p(40.0, 0.0), false), primary(p(40.0, 0.0), true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(40.0 + 10.0 * f64::from(k), 0.0))]);
    }
    assert!(crate::dim_view::dragging(), "the second drag is under way");
    h.frame_with(vec![primary(p(80.0, 0.0), false)]);
    h.frames(5);
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 80.0).abs() < 3.0, "both drags moved the value: {from:?} -> {to:?}");
}

/// #29997 review: a value pressed and held still for a frame, then moved past a click's reach
/// and released in a frame that also brings a fresh press elsewhere, moves to the release. The
/// fresh press took the remembered press's place before the release was matched to it, so on
/// the old code the value stayed put; without the fresh press the same drag moved it.
#[test]
fn a_quick_drag_released_before_a_fresh_press_in_one_frame_moves_the_value() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![primary(p(0.0, 0.0), true)]);
    h.frame_with(vec![]);
    let far = p(0.0, 120.0);
    h.frame_with(vec![egui::Event::PointerMoved(p(40.0, 0.0)), primary(p(40.0, 0.0), false), egui::Event::PointerMoved(far), primary(far, true)]);
    h.frame_with(vec![primary(far, false)]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "no drag is under way");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 40.0).abs() < 3.0 && (to[1] - from[1]).abs() < 3.0, "the value moved to the first release: {from:?} -> {to:?}");
}

/// #29997 review: a quick value drag whose motion and release arrive in the same frame as a
/// whole click elsewhere (move, release, press, release) moves the value to its own release.
/// On the old code only the frame's last press and release were matched, a click with no
/// motion, and the drag before it was lost: the value stayed put.
#[test]
fn a_quick_drag_batched_with_a_whole_click_after_it_moves_the_value() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![primary(p(0.0, 0.0), true)]);
    h.frame_with(vec![]);
    let far = p(0.0, 120.0);
    h.frame_with(vec![
        egui::Event::PointerMoved(p(40.0, 0.0)),
        primary(p(40.0, 0.0), false),
        egui::Event::PointerMoved(far),
        primary(far, true),
        primary(far, false),
    ]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "no drag is under way");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 40.0).abs() < 3.0 && (to[1] - from[1]).abs() < 3.0, "the value moved to the first release: {from:?} -> {to:?}");
}

/// #29997 review: a Middle click while Primary holds a value does not stop the value following
/// Primary. egui clears its shared press origin and its drag on the Middle release, and the
/// drag's start read both, so on the old code the value did not follow the pointer while held.
#[test]
fn a_middle_click_while_primary_holds_a_value_keeps_the_drag() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let button = |at: egui::Pos2, button: egui::PointerButton, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![button(p(0.0, 0.0), egui::PointerButton::Primary, true)]);
    h.frame_with(vec![button(p(0.0, 0.0), egui::PointerButton::Middle, true)]);
    h.frame_with(vec![button(p(0.0, 0.0), egui::PointerButton::Middle, false)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(10.0 * f64::from(k), 0.0))]);
    }
    assert!(crate::dim_view::dragging(), "the value follows Primary after the Middle click");
    h.frame_with(vec![button(p(40.0, 0.0), egui::PointerButton::Primary, false)]);
    h.frames(5);
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 40.0).abs() < 3.0, "the value moved with the drag: {from:?} -> {to:?}");
}

/// #29997 review: a value drag whose press, motion past a click's reach and release all arrive
/// in one frame moves the value, as when the press came a frame earlier. egui clears the
/// canvas's "pressed on" flag on the release, so on the old code the press counted as begun
/// off the canvas and the value stayed put.
#[test]
fn a_value_drag_pressed_moved_and_released_in_one_frame_moves_the_value() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![primary(p(0.0, 0.0), true), egui::Event::PointerMoved(p(40.0, 0.0)), primary(p(40.0, 0.0), false)]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "the release ends it");
    assert!(!crate::dim_view::editing(), "the release is not a click on the value");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 40.0).abs() < 3.0, "the value moved to the release: {from:?} -> {to:?}");
}

/// #29997 review: a value drag's release batched in one frame with a whole click on empty
/// canvas after it ends at its own release. The last release of the frame is the click's: on
/// the old code the value's final step read it and moved the value towards the click.
#[test]
fn a_click_batched_in_the_frame_of_a_value_drag_release_does_not_move_the_value() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({"dimension": "d1"})).unwrap();
    let p = |dx: f64, dy: f64| egui::pos2((from[0] + dx) as f32, (from[1] + dy) as f32);
    let primary = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0, 0.0))]);
    h.frame_with(vec![primary(p(0.0, 0.0), true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(10.0 * f64::from(k), 0.0))]);
    }
    assert!(crate::dim_view::dragging(), "the value drag is under way");
    let far = p(40.0, 120.0);
    h.frame_with(vec![primary(p(40.0, 0.0), false), egui::Event::PointerMoved(far), primary(far, true), primary(far, false)]);
    h.frames(5);
    assert!(!crate::dim_view::dragging(), "no drag is under way");
    let to = h.at(&json!({"dimension": "d1"})).unwrap();
    assert!((to[0] - from[0] - 40.0).abs() < 3.0 && (to[1] - from[1]).abs() < 3.0, "the value stays at its own release: {from:?} -> {to:?}");
}

/// #29994 review: with Automatic placement on, a diagonal line measured in Auto orientation
/// keeps the measurement the draft showed. The command reads Auto's axis from where the value
/// goes, so a spot that Automatic placement moves the value to could turn the shown horizontal
/// distance into the aligned length or the other way round. From pointers all round the line,
/// the dimension added with the option on measures what the same pointer adds with it off.
#[test]
fn automatic_placement_keeps_the_measurement_the_draft_showed() {
    let kind_at = |auto: bool, at: [f64; 2]| {
        let mut h = line([20., 20.]);
        crate::dim_view::set_auto_place(auto);
        h.frames(5);
        let name = h.app.session.doc.next_d_name();
        place(&mut h, &[[10., 10.]], at);
        h.step(&json!({"key":"Enter"})).unwrap();
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let kind = sk.constraints.iter().find(|c| c.param.as_deref() == Some(name.as_str())).map(|c| std::mem::discriminant(&c.kind));
        crate::dim_view::cancel();
        kind
    };
    for at in [[10., 32.], [24., 30.], [30., 24.], [32., 10.], [-4., 12.], [12., -4.]] {
        let off = kind_at(false, at);
        assert!(off.is_some(), "a dimension is added from {at:?}");
        assert_eq!(kind_at(true, at), off, "the pointer at {at:?} adds the same measurement with Automatic placement on");
    }
}

/// #29994 review: with Automatic placement on, a value typed for an ellipse's half-axis sets the
/// half-axis the draft shows. The ellipse's major half-axis is drawn as a distance from the
/// centre, and the automatic spot used to add `orientation: aligned` to it, which the command
/// reads as a plain distance, so the typed value became the minor radius. From spots by the
/// major and the minor axis ends, the option adds the constraint the same pointer adds with it
/// off.
#[test]
fn automatic_placement_keeps_the_ellipse_half_axis_the_draft_showed() {
    let added_at = |auto: bool, at: [f64; 2]| {
        crate::dim_view::cancel();
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.ellipse", json!({"center":[0,0],"major":[10,0],"minor_radius":5})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.app.cam.target = cad_values::Vec3::new(0.0, 0.0, 0.0);
        h.settle();
        crate::dim_view::set_auto_place(auto);
        h.frames(5);
        let name = h.app.session.doc.next_d_name();
        place(&mut h, &[[7.0711, 3.5355]], at);
        h.step(&json!({"key":"Enter"})).unwrap();
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let kind = sk.constraints.iter().find(|c| c.param.as_deref() == Some(name.as_str())).map(|c| format!("{:?}", c.kind));
        crate::dim_view::cancel();
        kind
    };
    for at in [[14., 1.], [-14., -1.], [1., 8.], [-1., -8.]] {
        let off = added_at(false, at);
        assert!(off.is_some(), "a dimension is added from {at:?}");
        assert_eq!(added_at(true, at), off, "the pointer at {at:?} adds the same half-axis with Automatic placement on");
    }
}

/// #29994 review: Escape pressed while a value is being dragged in the Dimension tool ends the
/// drag with the tool. The pointer then moves on with the button still down; the value stays
/// where it was at the Escape. On the old code the drag stayed held after the tool closed and
/// the value went on following the pointer until the release.
#[test]
fn escape_during_a_value_drag_ends_it_with_the_tool() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({ "dimension": "d1" })).unwrap();
    let a = egui::pos2(from[0] as f32, from[1] as f32);
    let none = egui::Modifiers::NONE;
    h.app.synthetic.push(egui::Event::PointerMoved(a));
    h.app.synthetic.push(egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: none });
    h.frames(2);
    for k in 1..=6 {
        h.app.synthetic.push(egui::Event::PointerMoved(a + egui::vec2(40.0, -30.0) * (k as f32 / 6.0)));
        h.frames(1);
    }
    h.frames(2);
    let at_escape = h.at(&json!({ "dimension": "d1" })).unwrap();
    assert!((at_escape[0] - from[0]).abs() > 20.0, "the drag moved the value first: {from:?} -> {at_escape:?}");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::dragged().is_none(), "Escape ended the drag");
    let b = a + egui::vec2(40.0, -30.0);
    for k in 1..=6 {
        h.app.synthetic.push(egui::Event::PointerMoved(b + egui::vec2(-60.0, 50.0) * (k as f32 / 6.0)));
        h.frames(1);
    }
    h.app.synthetic.push(egui::Event::PointerButton {
        pos: b + egui::vec2(-60.0, 50.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: none,
    });
    h.frames(5);
    let after = h.at(&json!({ "dimension": "d1" })).unwrap();
    assert!(
        (after[0] - at_escape[0]).abs() < 1.0 && (after[1] - at_escape[1]).abs() < 1.0,
        "the value stayed where Escape left it: {at_escape:?} -> {after:?}"
    );
    crate::dim_view::cancel();
}

/// Escape during a drag of several values leaves each where it was then, as for one value, and one
/// undo puts them all back.
#[test]
fn escape_during_a_drag_of_selected_dimensions_leaves_them_together() {
    let mut h = three_values();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.frames(5);
    h.app.session.selection = selected_values(&h, &["d1", "d2", "d3"]);
    let before = h.app.session.doc.to_json();
    let places = |h: &mut Harness| ["d1", "d2", "d3"].map(|n| h.at(&json!({ "dimension": n })).unwrap());
    let from = places(&mut h);
    let p = |dx: f32| egui::pos2(from[0][0] as f32 + dx, from[0][1] as f32);
    let primary = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0))]);
    h.frame_with(vec![primary(p(0.0), true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(10.0 * k as f32))]);
    }
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(crate::dim_view::dragged().is_none(), "Escape ended the drag");
    h.frame_with(vec![egui::Event::PointerMoved(p(90.0))]);
    h.frame_with(vec![primary(p(90.0), false)]);
    h.frames(5);
    let to = places(&mut h);
    for i in 0..3 {
        assert!(went([to[i][0] - from[i][0], to[i][1] - from[i][1]], [40.0, 0.0]), "{from:?} -> {to:?}");
    }
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    crate::dim_view::cancel();
}

/// #29994 (review): cancelling the Dimension tool ends a value drag under way at once, so no
/// drag state outlives the tool. The Escape test above cannot show it, since the viewport stops
/// feeding moves once the tool is gone; this one calls `cancel()` in the middle of a drag.
#[test]
fn cancelling_the_tool_ends_a_value_drag_under_way() {
    let (mut h, _) = dimension_tool_beside_d1();
    let from = h.at(&json!({ "dimension": "d1" })).unwrap();
    let a = egui::pos2(from[0] as f32, from[1] as f32);
    let none = egui::Modifiers::NONE;
    h.app.synthetic.push(egui::Event::PointerMoved(a));
    h.app.synthetic.push(egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: none });
    h.frames(2);
    for k in 1..=3 {
        h.app.synthetic.push(egui::Event::PointerMoved(a + egui::vec2(30.0, -20.0) * (k as f32 / 3.0)));
        h.frames(1);
    }
    assert!(crate::dim_view::dragged().is_some(), "the press and moves started a value drag");
    crate::dim_view::cancel();
    assert!(crate::dim_view::dragged().is_none(), "cancel() ended the drag");
}

/// #29994: while a new dimension is under way (its first line picked), a drag on another
/// dimension's value leaves that value where it is: the press belongs to the new dimension.
#[test]
fn dimension_tool_drag_leaves_values_alone_while_a_dimension_is_under_way() {
    let (mut h, second) = dimension_tool_beside_d1();
    h.step(&json!({"click":{"world":[6,-10,0]}})).unwrap();
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.clone()), Some(vec![second]));
    h.frames(40);
    let (from, to) = drag_d1(&mut h);
    assert!((to[0] - from[0]).abs() < 1.0 && (to[1] - from[1]).abs() < 1.0, "d1 did not move: {from:?} -> {to:?}");
    crate::dim_view::cancel();
}

/// #29994: with dimensions off in the selection filter, a drag in the Dimension tool leaves their
/// values where they are, as a click leaves them unedited.
#[test]
fn dimension_tool_drag_respects_the_selection_filter() {
    let (mut h, _) = dimension_tool_beside_d1();
    h.app.ui.pick_off.push("dimensions".into());
    h.frames(5);
    let (from, to) = drag_d1(&mut h);
    assert!((to[0] - from[0]).abs() < 1.0 && (to[1] - from[1]).abs() < 1.0, "a filtered-out value moved: {from:?} -> {to:?}");
    crate::dim_view::cancel();
}

/// #29994: Undo after a value drag in the Dimension tool puts the value back where it was, in one
/// step, and leaves the tool on.
#[test]
fn dimension_tool_drag_is_undone_in_one_step() {
    let (mut h, _) = dimension_tool_beside_d1();
    let (from, to) = drag_d1(&mut h);
    assert!((to[0] - from[0]).abs() > 20.0, "the drag moved the value: {from:?} -> {to:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(5);
    let back = h.at(&json!({"dimension":"d1"})).unwrap();
    assert!((back[0] - from[0]).abs() < 1.0 && (back[1] - from[1]).abs() < 1.0, "undo put it back: {from:?} -> {back:?}");
    crate::dim_view::cancel();
}

/// Three lines l1, l2 and l3 apart from each other, each with its length dimension (d1, d2 and d3),
/// and no tool on.
fn three_values() -> Harness {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    for (points, value, at) in [([[0, -10], [12, -10]], 12, [6, -16]), ([[-8, -10], [-8, 0]], 10, [-14, -5])] {
        let made = h.app.run("sketch.line", json!({"points": points, "infer": false})).unwrap();
        let id = made["created"]["curves"][0].as_str().unwrap().to_string();
        h.app.run("sketch.dimension", json!({"entities": [id], "value": value, "text_at": at})).unwrap();
    }
    h.settle();
    h
}

/// The selection that holds the dimensions `names`.
fn selected_values(h: &Harness, names: &[&str]) -> Vec<Sel> {
    let sk = h.app.session.doc.sketch(1).unwrap();
    let id = |name: &str| sk.constraints.iter().find(|c| c.param.as_deref() == Some(name)).unwrap().id.clone();
    names.iter().map(|name| Sel::SketchConstraint { id: id(name) }).collect()
}

/// Drags the value of `name` by (40, -30) screen points; returns how far each of d1, d2 and d3
/// went on screen.
fn drag_among_three(h: &mut Harness, name: &str) -> [[f64; 2]; 3] {
    let places = |h: &mut Harness| ["d1", "d2", "d3"].map(|n| h.at(&json!({ "dimension": n })).unwrap());
    // Past a double-click on the value that was pressed last.
    h.frames(40);
    let from = places(h);
    drag_value(h, name);
    let to = places(h);
    [0, 1, 2].map(|i| [to[i][0] - from[i][0], to[i][1] - from[i][1]])
}

fn went(way: [f64; 2], by: [f64; 2]) -> bool {
    (way[0] - by[0]).abs() < 1.5 && (way[1] - by[1]).abs() < 1.5
}

/// A drag on one of several selected dimensions moves them all by the pointer's way, each from its
/// own place, with no tool and with the Dimension tool: one undo step, and the selection holds, so
/// they can be dragged again. Before, only the pressed one moved.
#[test]
fn a_drag_on_a_selected_dimension_moves_every_selected_one() {
    for tool in [false, true] {
        let mut h = three_values();
        if tool {
            h.step(&json!({"start":"sketch.dimension"})).unwrap();
            h.frames(5);
        }
        let picked = selected_values(&h, &["d1", "d2", "d3"]);
        h.app.session.selection = picked.clone();
        let (before, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
        let ways = drag_among_three(&mut h, "d2");
        assert!(ways.iter().all(|way| went(*way, [40.0, -30.0])), "tool {tool}: {ways:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "tool {tool}: one undo step");
        assert_eq!(h.app.session.selection, picked, "tool {tool}: the selection holds");
        let once = h.app.session.doc.to_json();
        let again = drag_among_three(&mut h, "d1");
        assert!(again.iter().all(|way| went(*way, [40.0, -30.0])), "tool {tool}: dragged again: {again:?}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), once, "tool {tool}: the second drag undone");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before, "tool {tool}: one undo puts them all back");
        crate::dim_view::cancel();
    }
}

/// A drag on a dimension outside the selection moves that one alone.
#[test]
fn a_drag_on_an_unselected_dimension_moves_only_it() {
    let mut h = three_values();
    h.app.session.selection = selected_values(&h, &["d1", "d3"]);
    let ways = drag_among_three(&mut h, "d2");
    assert!(went(ways[1], [40.0, -30.0]), "{ways:?}");
    assert!(went(ways[0], [0.0, 0.0]) && went(ways[2], [0.0, 0.0]), "the selected ones stay: {ways:?}");
}

/// Geometry and a constraint badge selected with the dimensions neither move nor stop the drag,
/// and no value changes.
#[test]
fn a_drag_of_selected_dimensions_leaves_the_selected_geometry_where_it_is() {
    let mut h = three_values();
    h.app.run("sketch.constraint.horizontal_vertical", json!({"line": "l1"})).unwrap();
    let sketch = |h: &Harness| h.app.session.doc.sketch(1).unwrap().clone();
    let start = sketch(&h);
    let badge = start.constraints.iter().find(|c| !c.kind.is_dimension()).expect("the horizontal constraint").id.clone();
    let mut picked = vec![Sel::SketchCurve { id: "l1".into(), sketch: None }, Sel::SketchPoint { id: start.points[1].id.clone() }];
    picked.push(Sel::SketchConstraint { id: badge });
    picked.extend(selected_values(&h, &["d1", "d2"]));
    h.app.session.selection = picked.clone();
    h.settle();
    let undo = h.app.session.undo.len();
    let ways = drag_among_three(&mut h, "d1");
    assert!(went(ways[0], [40.0, -30.0]) && went(ways[1], [40.0, -30.0]), "{ways:?}");
    assert!(went(ways[2], [0.0, 0.0]), "the unselected one stays: {ways:?}");
    let end = sketch(&h);
    for (a, b) in start.points.iter().zip(&end.points) {
        assert!(a.pos.dist(b.pos) < 1e-9, "{} moved", a.id);
    }
    for (a, b) in start.constraints.iter().zip(&end.constraints) {
        assert_eq!((&a.id, a.kind.value()), (&b.id, b.kind.value()));
    }
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.selection, picked);
}

/// A dimension a closed group holds keeps its rule in a selection too: with the Dimension tool on
/// it stays while the others move, and with no tool it moves with them.
#[test]
fn a_group_held_dimension_in_a_dragged_selection_moves_only_with_no_tool() {
    for tool in [false, true] {
        let mut h = three_values();
        let group = h.app.run("sketch.group.make", json!({"curves": ["l1"]})).unwrap()["group"].clone();
        h.app.run("sketch.group.properties", json!({"group": group, "show_constraints": true})).unwrap();
        let picked = selected_values(&h, &["d1", "d2"]);
        let held = h.app.session.doc.sketch(1).unwrap().is_held(match &picked[0] {
            Sel::SketchConstraint { id } => id,
            other => panic!("{other:?}"),
        });
        assert!(held, "the closed group holds d1");
        if tool {
            h.step(&json!({"start":"sketch.dimension"})).unwrap();
        }
        h.app.session.selection = picked;
        let ways = drag_among_three(&mut h, "d2");
        assert!(went(ways[1], [40.0, -30.0]), "tool {tool}: {ways:?}");
        assert!(went(ways[0], if tool { [0.0, 0.0] } else { [40.0, -30.0] }), "tool {tool}: {ways:?}");
        crate::dim_view::cancel();
    }
}

/// A view panned under a drag of several values leaves each where it was in the sketch, and they
/// all follow the pointer from there.
#[test]
fn a_pan_during_a_drag_of_selected_dimensions_keeps_them_together() {
    let mut h = three_values();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.frames(5);
    h.app.session.selection = selected_values(&h, &["d1", "d2", "d3"]);
    let places = |h: &mut Harness| ["d1", "d2", "d3"].map(|n| h.at(&json!({ "dimension": n })).unwrap());
    let from = places(&mut h);
    let shift = screen(&mut h, [0.0, 0.0]) - screen(&mut h, [5.0, 0.0]);
    let p = |dx: f32| egui::pos2(from[0][0] as f32 + dx, from[0][1] as f32);
    let primary = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(p(0.0))]);
    h.frame_with(vec![primary(p(0.0), true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(p(5.0 * k as f32))]);
    }
    h.app.cam.target.x += 5.0;
    h.frames(2);
    for k in 5..=8 {
        h.frame_with(vec![egui::Event::PointerMoved(p(5.0 * k as f32))]);
    }
    h.frame_with(vec![primary(p(40.0), false)]);
    h.frames(5);
    let to = places(&mut h);
    let by = [40.0 + f64::from(shift.x), f64::from(shift.y)];
    for i in 0..3 {
        assert!(went([to[i][0] - from[i][0], to[i][1] - from[i][1]], by), "{from:?} -> {to:?}, by {by:?}");
    }
    crate::dim_view::cancel();
}

/// #37132: with the undo history full, which drops its oldest step for each new one, a drag is still
/// one undo step, and several dimensions dragged together drop no more old steps than one does.
#[test]
fn a_dimension_drag_is_one_undo_step_with_a_full_history() {
    let mut h = three_values();
    let mut len = 0;
    for i in 0.. {
        h.app.run("parameters.add", json!({"name": format!("fill{i}"), "expression": "1 mm"})).unwrap();
        if h.app.session.undo.len() == len {
            break;
        }
        len = h.app.session.undo.len();
    }
    assert!(len > 100, "the history filled up: {len}");
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.frames(5);
    h.app.session.selection = selected_values(&h, &["d1", "d2", "d3"]);
    let last = h.app.session.undo.last().unwrap().doc.clone();
    let (from, to) = drag_d1(&mut h);
    assert!((to[0] - from[0]).abs() > 20.0, "the drag moved the value: {from:?} -> {to:?}");
    let undo = &h.app.session.undo;
    assert!(undo.len() <= len && undo.len() + 2 >= len, "{len} steps, then {}", undo.len());
    assert!(std::sync::Arc::ptr_eq(&undo[undo.len() - 2].doc, &last), "one step on top of the last one before the drag");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(5);
    let back = h.at(&json!({"dimension":"d1"})).unwrap();
    assert!((back[0] - from[0]).abs() < 1.0 && (back[1] - from[1]).abs() < 1.0, "undo put it back: {from:?} -> {back:?}");
    crate::dim_view::cancel();
}

/// #29994: while a value is open in the editor, a drag on it does not move it: presses then belong
/// to the editor (a press away closes it).
#[test]
fn dimension_tool_drag_waits_while_a_value_is_open() {
    let (mut h, _) = dimension_tool_beside_d1();
    h.step(&json!({"click":{"dimension":"d1"}})).unwrap();
    assert!(crate::dim_view::editing(), "the click opened d1");
    let (from, to) = drag_d1(&mut h);
    assert!((to[0] - from[0]).abs() < 1.0 && (to[1] - from[1]).abs() < 1.0, "an open value moved: {from:?} -> {to:?}");
    crate::dim_view::cancel();
}

/// #29994: a drag that starts on empty space in the Dimension tool moves no dimension, and right
/// after a value drag a click on geometry still starts a new dimension.
#[test]
fn dimension_tool_drag_elsewhere_moves_nothing_and_the_tool_goes_on() {
    let (mut h, second) = dimension_tool_beside_d1();
    let d1 = h.at(&json!({"dimension":"d1"})).unwrap();
    let empty = h.at(&json!({"sketch":[40, 30]})).unwrap();
    h.step(&json!({"drag":[empty, [empty[0] + 40.0, empty[1] + 20.0]], "steps": 6})).unwrap();
    h.frames(5);
    let still = h.at(&json!({"dimension":"d1"})).unwrap();
    assert!((still[0] - d1[0]).abs() < 1.0 && (still[1] - d1[1]).abs() < 1.0, "a drag off every value moved d1: {d1:?} -> {still:?}");
    drag_d1(&mut h);
    h.frames(40);
    h.step(&json!({"click":{"world":[6,-10,0]}})).unwrap();
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.clone()), Some(vec![second]), "a click on geometry after the drag picks it");
    crate::dim_view::cancel();
}

/// Places a dimension on l1 ([0,0]–[20,0]) with the pointer at world [10, -12], well below the
/// usual spot, accepts its value and returns the new dimension's name and where its value is
/// drawn (screen).
fn place_on_l1_below(h: &mut Harness) -> (String, egui::Pos2) {
    let name = h.app.session.doc.next_d_name();
    place(h, &[[10., 0.]], [10., -12.]);
    type_value(h, "20");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing(), "{}", h.call("ui.inspect", json!({})));
    h.frames(5);
    let at = crate::dim_view::text_at(&name).expect("the new value is drawn");
    (name, at)
}

/// #29994: with Automatic placement off (the default), a new value goes exactly where it was
/// clicked, as before; with it on and nothing in the way, it goes to the usual distance below
/// the line, on the pointer's side, instead of where the pointer was.
#[test]
fn automatic_placement_moves_a_free_value_to_the_usual_spot_on_the_pointers_side() {
    let mut h = line([20., 0.]);
    assert!(!crate::dim_view::auto_place(), "off until the checkbox is clicked");
    let (line_y, pointer) = (screen(&mut h, [10., 0.]), screen(&mut h, [10., -12.]));
    let (_, off) = place_on_l1_below(&mut h);
    assert!((off - pointer).length() < 2.0, "off: the value stays where it was clicked: {off:?} {pointer:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    crate::dim_view::set_auto_place(true);
    h.frames(5);
    let (_, on) = place_on_l1_below(&mut h);
    assert!(on.y > line_y.y + 10.0, "on: below the line, the pointer's side: {on:?} line {line_y:?}");
    assert!(on.y < pointer.y - 10.0, "on: nearer the line than the pointer was: {on:?} pointer {pointer:?}");
    assert!((on.x - line_y.x).abs() < 2.0, "on: centred on its line: {on:?} {line_y:?}");
    crate::dim_view::cancel();
}

/// #29994: a value whose usual spot holds another dimension's value, with that dimension's lines
/// all round the spots below, goes above the line instead: it overlaps no value, and its
/// dimension line crosses no other dimension's lines. On the old code the value stays at the
/// pointer, below the line, inside the other dimension's lines.
#[test]
fn automatic_placement_takes_the_free_side_when_the_pointers_side_is_taken() {
    let mut h = line([20., 0.]);
    crate::dim_view::set_auto_place(true);
    h.frames(5);
    // Where the value goes with nothing in the way, in world units.
    let (_, free) = place_on_l1_below(&mut h);
    h.app.run("edit.undo", json!({})).unwrap();
    let (y0, y1) = (screen(&mut h, [0., 0.]).y, screen(&mut h, [0., 1.]).y);
    let free_y = f64::from((free.y - y0) / (y1 - y0));
    // A line further below, dimensioned with its value at exactly that spot: its dimension line
    // runs where the new one's would, and its extension lines reach up past it.
    h.app.run("sketch.line", json!({"points":[[0,-30],[20,-30]],"infer":false})).unwrap();
    let blocker =
        h.app.run("sketch.dimension", json!({"entities":["l2"],"value":20,"text_at":[10, free_y]})).unwrap()["param"].as_str().unwrap().to_string();
    h.settle();
    let line_y = screen(&mut h, [10., 0.]).y;
    let (name, at) = place_on_l1_below(&mut h);
    let rects = crate::dim_view::text_rects();
    let rect_of =
        |param: &str| crate::dim_view::text_at(param).and_then(|p| rects.iter().find(|(_, r)| (r.center() - p).length() < 0.5)).map(|(_, r)| *r);
    let (mine, theirs) = (rect_of(&name).expect("new value drawn"), rect_of(&blocker).expect("blocker drawn"));
    assert!(!mine.intersects(theirs), "the values do not overlap: {mine:?} {theirs:?}");
    assert!(at.y < line_y - 10.0, "the free side, above the line: {at:?} line at {line_y}");
    crate::dim_view::cancel();
}

/// #29994: a value placed automatically is moved by hand as any other, with the Dimension tool
/// on, and stays where it was dragged: the automatic choice is made once, when it is added.
#[test]
fn an_automatically_placed_value_moves_by_hand_and_stays() {
    let mut h = line([20., 0.]);
    crate::dim_view::set_auto_place(true);
    h.frames(5);
    let (name, _) = place_on_l1_below(&mut h);
    h.frames(40);
    let (from, to) = drag_value(&mut h, &name);
    assert!((to[0] - from[0] - 40.0).abs() < 3.0 && (to[1] - from[1] + 30.0).abs() < 3.0, "it follows the drag: {from:?} -> {to:?}");
    h.frames(10);
    let still = h.at(&json!({ "dimension": name })).unwrap();
    assert!((still[0] - to[0]).abs() < 1.0 && (still[1] - to[1]).abs() < 1.0, "it stays where it was dragged: {to:?} -> {still:?}");
    crate::dim_view::cancel();
}

/// #29997 review (bherbruck): Automatic placement is a mode of the Dimension tool, not a
/// preference. It is off until its checkbox is clicked, and the tool keeps the last state for
/// the next time it runs, after another tool, as Project to Surface keeps its direction.
#[test]
fn the_tools_checkbox_is_kept_for_the_next_time_the_tool_runs() {
    let mut h = line([20., 0.]);
    assert!(!crate::dim_view::auto_place(), "off until the checkbox is clicked");
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    crate::dim_view::set_auto_place(true);
    h.step(&json!({"start":"sketch.line"})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    assert!(crate::dim_view::auto_place(), "the tool runs again with the box still on");
    crate::dim_view::set_auto_place(false);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    assert!(!crate::dim_view::auto_place(), "and off again once it was switched off");
    crate::dim_view::cancel();
}

/// A line from the origin to `end` with Preferences › Sketch › Dimension values set to In a
/// window (#7246).
fn windowed(end: [f64; 2]) -> Harness {
    let mut h = line(end);
    h.call("ui.prefs", json!({"dimension_input": "window"}));
    h
}

/// The value the open new dimension's window holds.
fn draft_value() -> String {
    crate::dim_view::draft_preview().map(|(expr, _, _)| expr).unwrap_or_default()
}

/// In a window, the Dimension tool places the text first and the window opens on it. Its arrows,
/// Up/Down and the wheel over the field step the value while the sketch previews it, nothing
/// reaches the design before the check, the check adds the dimension in one undo step, and the
/// tool stays on for the next dimension.
#[test]
fn a_new_dimension_in_the_window_steps_previews_and_applies_once() {
    let mut h = windowed([20., 0.]);
    let original = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    assert_eq!(crate::dim_view::live(), None, "no value follows the pointer before the text is placed");
    assert!(!crate::dim_view::editing());
    h.step(&json!({"click":{"world":[10,6,0]}})).unwrap();
    h.frames(3);
    assert!(crate::dim_view::editing(), "placing the text opens the window");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")), "its field takes the keyboard");
    let window = crate::scenario::rect_of("dimwin").expect("the window is shown");
    let drawable = h.app.viewport.layout.as_ref().unwrap().drawable;
    assert!(drawable.contains_rect(window), "the window {window:?} stays in the view {drawable:?}");
    assert_eq!(draft_value(), "20 mm");
    let arrow = crate::scenario::handle_at("dimwin:up");
    for _ in 0..3 {
        h.step(&json!({"click":{"handle":"dimwin:up"}})).unwrap();
    }
    h.frames(2);
    assert_eq!(crate::scenario::handle_at("dimwin:up"), arrow, "the window stays put while the value moves the text");
    let (value, dimension, _) = crate::dim_view::draft_preview().unwrap();
    assert_eq!(value, "23 mm");
    assert!((dimension.kind.value().unwrap() - 23.).abs() < 1e-6, "the sketch previews the stepped value");
    assert!(crate::scenario::count_of("dimwin:preview_curves").unwrap_or(0.0) > 0.0, "what the value moves is drawn");
    assert_eq!(h.app.session.doc.to_json(), original, "nothing reaches the design before OK");
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")), "the arrows leave the keyboard with the field");
    // The wheel over the field steps it instead of zooming the view.
    let cam = h.app.cam;
    let field = crate::scenario::rect_of("dimwin:value").unwrap();
    h.call("ui.scroll", json!({"x": field.center().x, "y": field.center().y, "delta": -40.0}));
    h.frames(2);
    assert_eq!(draft_value(), "22 mm");
    assert_eq!(h.app.cam, cam, "the view did not zoom");
    h.step(&json!({"key":"ArrowUp"})).unwrap();
    h.frames(2);
    assert_eq!(draft_value(), "23 mm");
    h.step(&json!({"click":{"handle":"dimwin:ok"}})).unwrap();
    h.frames(2);
    assert!(!crate::dim_view::editing(), "{}", h.call("ui.inspect", json!({})));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let dimension = sk.constraints.iter().find(|c| c.param.is_some()).expect("the dimension was added");
    assert!((dimension.kind.value().unwrap() - 23.).abs() < 1e-6);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.picks.len())), Some(("sketch.dimension", 0)), "the tool stays on for the next one");
    crate::dim_view::cancel();
}

/// The key chosen for fine steps works in the dimension window's field (#37117): from 20 mm, Up
/// with it held gives 20.1 and a click on the up arrow with it held 20.2. Its field reads the key
/// in every frame it has the keyboard, which must not wait for the input it is reading. macOS's
/// Control+click stays a click on the arrows only where Ctrl makes the fine steps.
#[test]
fn the_dimension_window_steps_finely_with_the_chosen_key() {
    for key in ["alt", "shift", "ctrl"] {
        let mut h = windowed([20., 0.]);
        h.call("ui.prefs", json!({"fine_step_key": key}));
        place(&mut h, &[[10., 0.]], [10., 6.]);
        h.frames(3);
        assert_eq!(draft_value(), "20 mm", "{key}");
        h.step(&json!({"key": "ArrowUp", (key): true})).unwrap();
        h.frames(2);
        assert_eq!(draft_value(), "20.1 mm", "{key} and Up");
        h.step(&json!({"click": {"handle": "dimwin:up"}, (key): true})).unwrap();
        h.frames(2);
        assert_eq!(draft_value(), "20.2 mm", "{key} and a click on the arrow");
        let up = crate::scenario::handle_at("dimwin:up").unwrap();
        let kept = crate::value_step::control_click_steps(&h.ctx).iter().any(|r| r.contains(up));
        assert_eq!(kept, key == "ctrl", "{key}");
        crate::dim_view::cancel();
    }
}

/// #25905: the window keeps its value selected until the person takes the field over, so the
/// first key replaces the measured number instead of being added to it. A field that misses the
/// keyboard for a frame collapses its selection to a caret (a WebView2 showed it before the value,
/// #11204), and the caret sat after the unit, so a typed digit joined the value: `3.93442 mm5`.
/// Typed without Ctrl+A, as a person does.
#[test]
fn the_dimension_window_keeps_its_value_selected_until_the_person_types() {
    let mut h = windowed([20., 0.]);
    place(&mut h, &[[10., 0.]], [10., 6.]);
    h.frames(4);
    assert_eq!(draft_value(), "20 mm");
    // The field without the keyboard for a frame: what is selected is now a caret after the unit.
    caret_without_the_person(&h, 5);
    h.frames(2);
    let (a, b) = caret(&h).expect("the field has a caret");
    assert_eq!((a.min(b), a.max(b)), (0, 5), "the whole value is selected again");
    keys(&mut h, "5");
    assert_eq!(draft_value(), "5", "typing replaces the measured value");
    crate::dim_view::cancel();
}

/// The cross and Esc drop only the dimension in the window: nothing is added and the Dimension
/// tool stays on. Esc with no window open then puts the tool down, as before.
#[test]
fn the_window_cross_and_escape_drop_only_this_dimension() {
    let mut h = windowed([20., 0.]);
    let original = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    place(&mut h, &[[10., 0.]], [10., 6.]);
    h.step(&json!({"click":{"handle":"dimwin:up"}})).unwrap();
    h.step(&json!({"click":{"handle":"dimwin:cancel"}})).unwrap();
    h.frames(2);
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.doc.to_json(), original);
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.picks.len())), Some(("sketch.dimension", 0)));
    place(&mut h, &[[10., 0.]], [10., 6.]);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.doc.to_json(), original);
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.dimension"), "Esc in the window leaves the tool on");
    h.frames(40);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.tool.is_none(), "Esc with no window open ends the tool");
    crate::dim_view::cancel();
}

/// Double-clicking an existing dimension opens the window too. Typing and stepping preview the
/// sketch without touching the design, a value OK would refuse says why under the field, an
/// expression is left as typed by the arrows, and Enter applies the value in one undo step.
#[test]
fn double_clicking_a_dimension_opens_the_window_with_a_live_preview() {
    let mut h = windowed([20., 0.]);
    h.app.run("parameters.add", json!({"name":"width","expression":"30 mm"})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    h.settle();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.frames(40);
    h.step(&json!({"click":{"dimension":"d1"},"double":true})).unwrap();
    h.frames(3);
    assert!(crate::dim_view::editing() && crate::scenario::rect_of("dimwin").is_some(), "the window opens on the dimension");
    type_value(&mut h, "26");
    h.frames(2);
    assert!(crate::scenario::count_of("dimwin:preview_curves").unwrap_or(0.0) > 0.0, "the sketch previews 26");
    h.step(&json!({"key":"ArrowUp"})).unwrap();
    h.frames(2);
    assert!(h.widget("27").is_some(), "Up stepped the value: {}", h.call("ui.inspect", json!({})));
    assert_eq!(h.app.session.doc.to_json(), before, "nothing reaches the design before OK");
    type_value(&mut h, "no_such_name");
    h.frames(2);
    assert!(crate::scenario::rect_of("dialog:report:dimension_error").is_some(), "the refusal shows under the field");
    assert_eq!(crate::scenario::count_of("dimwin:preview_curves"), Some(0.0), "a refused value previews nothing");
    type_value(&mut h, "width - 4");
    h.step(&json!({"click":{"handle":"dimwin:up"}})).unwrap();
    h.frames(2);
    assert!(h.widget("width - 4").is_some(), "an expression is left as typed");
    type_value(&mut h, "27");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert!(!crate::dim_view::editing());
    assert!((h.app.session.doc.eval("d1", solidcraft_engine::doc::expr::Kind::Length).unwrap() - 27.).abs() < 1e-6);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    crate::dim_view::cancel();
}

/// The window open on `d1` of two lines whose dimensions use the user parameters `corner_r` (6 mm)
/// and `foot` (2 mm): `d1` is `d1_expr`, `d2` is `corner_r + 4`.
fn parameter_window(d1_expr: &str) -> Harness {
    let mut h = windowed([20., 0.]);
    h.app.run("sketch.line", json!({"points":[[0,10],[15,10]]})).unwrap();
    h.app.run("parameters.add", json!({"name":"corner_r","expression":"6 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name":"foot","expression":"2 mm"})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":d1_expr,"text_at":[10,-6]})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l2"],"value":"corner_r + 4","text_at":[8,16]})).unwrap();
    h.settle();
    h.frames(40);
    h.step(&json!({"click":{"dimension":"d1"},"double":true})).unwrap();
    h.frames(3);
    assert!(crate::dim_view::editing() && crate::scenario::rect_of("dimwin").is_some(), "the window opens on d1");
    h
}

/// The parameter rows the open window shows, in order.
fn parameter_rows() -> Vec<String> {
    crate::scenario::handles("dimwin:param:").into_iter().map(|(name, _)| name.trim_start_matches("dimwin:param:").to_string()).collect()
}

fn type_in_row(h: &mut Harness, name: &str, text: &str) {
    h.step(&json!({"click":{"handle":format!("dimwin:param:{name}")}})).unwrap();
    h.frames(2);
    type_value(h, text);
    h.frames(2);
}

fn length(h: &Harness, name: &str) -> f64 {
    h.app.session.doc.eval(name, solidcraft_engine::doc::expr::Kind::Length).unwrap_or(f64::NAN)
}

/// A dimension driven by a user parameter (`corner_r`) offers that parameter's value in its
/// window (#16319): changing it there changes the parameter itself, so every dimension using it
/// follows and the dimension keeps its expression, with OK in one undo step.
#[test]
fn a_parameter_changed_in_the_dimension_window_changes_everywhere_it_is_used() {
    let mut h = parameter_window("corner_r");
    assert_eq!(parameter_rows(), ["corner_r"]);
    let undo = h.app.session.undo.len();
    type_in_row(&mut h, "corner_r", "8");
    assert!(crate::dim_view::editing(), "a click into the row keeps the window open");
    assert!((length(&h, "corner_r") - 6.).abs() < 1e-9, "nothing reaches the design before OK");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert!(!crate::dim_view::editing(), "Enter in the row applies the window");
    assert_eq!(h.app.session.doc.param("corner_r").unwrap().expr, "8 mm", "a bare number takes the parameter's own unit");
    assert!((length(&h, "corner_r") - 8.).abs() < 1e-9);
    assert_eq!(h.app.session.doc.param("d1").unwrap().expr, "corner_r", "the dimension keeps its link");
    assert!((length(&h, "d1") - 8.).abs() < 1e-9);
    assert!((length(&h, "d2") - 12.).abs() < 1e-9, "the other dimension using it follows");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.param("corner_r").unwrap().expr, "6 mm");
    assert!((length(&h, "d2") - 10.).abs() < 1e-9);
    crate::dim_view::cancel();
}

/// #26735: With the preference still on In the view, a dimension whose value names a user
/// parameter opens the window: in the box a typed number replaces `corner_r` and cuts the
/// dimension's link to the parameter and to every other dimension using it, while the window's
/// row changes the parameter everywhere. A plain-number dimension keeps the box.
#[test]
fn a_parameter_driven_dimension_opens_the_window_with_the_view_preference() {
    let mut h = line([20., 0.]);
    h.app.run("sketch.line", json!({"points":[[0,10],[15,10]]})).unwrap();
    h.app.run("parameters.add", json!({"name":"corner_r","expression":"6 mm"})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"corner_r","text_at":[10,-6]})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l2"],"value":"12","text_at":[8,16]})).unwrap();
    h.settle();
    h.frames(40);
    h.step(&json!({"click":{"dimension":"d1"},"double":true})).unwrap();
    h.frames(3);
    assert!(crate::dim_view::editing(), "double-clicking a parameter-driven dimension opens it");
    assert!(crate::scenario::rect_of("dimwin").is_some(), "it opens the window with the view preference");
    assert_eq!(parameter_rows(), ["corner_r"], "the window offers the parameter's row");
    type_in_row(&mut h, "corner_r", "8");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.doc.param("corner_r").unwrap().expr, "8 mm", "the row changes the parameter");
    assert_eq!(h.app.session.doc.param("d1").unwrap().expr, "corner_r", "the dimension keeps its link");
    // A plain-number dimension keeps the box with the same preference.
    crate::dim_view::cancel();
    h.frames(5);
    crate::dim_view::edit_param(&h.app, "d2");
    h.frames(3);
    assert!(crate::dim_view::editing(), "a plain number still edits");
    assert!(crate::scenario::rect_of("dimwin").is_none(), "a plain number gets no window");
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_dim_edit_area"))).is_some(), "it opens the box");
    crate::dim_view::cancel();
}

/// A row's bare number is written in its parameter's own unit (a length's, an angle's), a
/// unitless parameter's stays a number, and an explicit unit or an expression is kept as typed.
#[test]
fn a_parameter_row_writes_a_bare_number_in_the_parameter_s_unit() {
    let mut h = parameter_window("corner_r");
    h.app.run("parameters.add", json!({"name":"tilt","expression":"10 deg"})).unwrap();
    h.app.run("parameters.add", json!({"name":"count","expression":"3","unit":""})).unwrap();
    let doc = h.app.session.doc.clone();
    let typed: std::collections::BTreeMap<String, String> =
        [("corner_r", "8"), ("tilt", "30"), ("count", "4"), ("foot", "0.1 in")].into_iter().map(|(n, t)| (n.into(), t.into())).collect();
    let changes = crate::dim_view::window::parameter_changes(&doc, "d1", "corner_r + tilt + count + foot", &typed).unwrap();
    let written = |name: &str| changes.get(name).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
    assert_eq!(written("corner_r"), "8 mm");
    assert_eq!(written("tilt"), "30 deg");
    assert_eq!(written("count"), "4");
    assert_eq!(written("foot"), "0.1 in", "an explicit unit stays");
    let typed: std::collections::BTreeMap<String, String> = [("corner_r".to_string(), "foot * 2".to_string())].into_iter().collect();
    let changes = crate::dim_view::window::parameter_changes(&doc, "d1", "corner_r", &typed).unwrap();
    assert_eq!(changes.get("corner_r").and_then(serde_json::Value::as_str), Some("foot * 2"), "an expression stays as typed");
    crate::dim_view::cancel();
}

/// Each user parameter the expression names gets one row, in the order they first appear; a
/// dimension's own parameter (`d2`) and a plain number get none. With rows the window widens so a
/// long expression shows whole. Cancel drops a row's change.
#[test]
fn the_dimension_window_lists_the_user_parameters_its_expression_names() {
    let mut h = parameter_window("corner_r * 2 - foot");
    assert_eq!(parameter_rows(), ["corner_r", "foot"]);
    h.step(&json!({"click":{"handle":"dimwin:value"}})).unwrap();
    type_value(&mut h, "foot + corner_r + foot + d2");
    h.frames(2);
    assert_eq!(parameter_rows(), ["foot", "corner_r"], "the rows follow what is typed, each once, without d2");
    let width = || crate::scenario::rect_of("dimwin").map_or(0.0, |r| r.width());
    let wide = width();
    type_value(&mut h, "20");
    h.frames(2);
    assert!(parameter_rows().is_empty(), "a plain number has no parameter rows");
    let usual = width();
    assert!(wide > usual + 1.0, "with rows the window widens to show a long expression whole ({wide} vs {usual})");
    type_value(&mut h, "foot * 3");
    h.frames(2);
    let before = h.app.session.doc.to_json();
    type_in_row(&mut h, "foot", "5");
    h.step(&json!({"click":{"handle":"dimwin:cancel"}})).unwrap();
    h.frames(2);
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.doc.to_json(), before, "Cancel drops the parameter's change too");
    crate::dim_view::cancel();
}

/// A row value the parameter cannot take says why under the rows, and OK applies nothing: neither
/// the parameter nor the dimension's value.
#[test]
fn an_invalid_parameter_value_in_the_dimension_window_applies_nothing() {
    let mut h = parameter_window("corner_r");
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    type_in_row(&mut h, "corner_r", "no_such_name");
    assert!(crate::scenario::rect_of("dialog:report:dimension_parameter_error").is_some(), "the refusal shows under the rows");
    h.step(&json!({"click":{"handle":"dimwin:ok"}})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::editing(), "a refused value keeps the window open");
    assert_eq!(h.app.session.doc.to_json(), before, "nothing was applied");
    assert_eq!(h.app.session.undo.len(), undo);
    crate::dim_view::cancel();
}

/// The arrows keep the unit and decimal mark a value is written in: a length steps by the length
/// step converted to that unit (a bare number is in the design's unit), an angle by the angle
/// step, and anything but a plain number is left alone.
#[test]
fn window_steps_keep_the_written_unit_and_decimal_mark() {
    use crate::dim_view::window::stepped;
    use solidcraft_engine::doc::expr::Kind::{Angle, Length};
    assert_eq!(stepped("20 mm", 1.0, Length, "mm", 1.0, 1.0).as_deref(), Some("21 mm"));
    assert_eq!(stepped("20", -1.0, Length, "mm", 0.5, 1.0).as_deref(), Some("19.5"));
    assert_eq!(stepped("1 in", 1.0, Length, "mm", 2.54, 1.0).as_deref(), Some("1.1 in"));
    assert_eq!(stepped("1", 1.0, Length, "in", 2.54, 1.0).as_deref(), Some("1.1"), "a bare length is in the design's unit");
    assert_eq!(stepped("3\"", 10.0, Length, "mm", 2.54, 1.0).as_deref(), Some("4\""));
    assert_eq!(stepped("2,5 cm", 1.0, Length, "mm", 1.0, 1.0).as_deref(), Some("2,6 cm"));
    assert_eq!(stepped("45 deg", -1.0, Angle, "mm", 1.0, 5.0).as_deref(), Some("40 deg"));
    assert_eq!(stepped("45", 0.1, Angle, "in", 1.0, 1.0).as_deref(), Some("45.1"), "a bare angle is in degrees");
    assert_eq!(stepped("width / 2", 1.0, Length, "mm", 1.0, 1.0), None);
    assert_eq!(stepped("20 deg", 1.0, Length, "mm", 1.0, 1.0), None, "a length does not step an angle");
}

/// Dimension values default to In the view with steps of 1 mm and 1°; the choice and the steps
/// save, out-of-range steps and unknown choices are refused, and the Sketch page's Restore
/// Defaults and Cancel treat them as the page's own.
#[test]
fn the_dimension_window_preferences_default_save_and_reset() {
    use crate::prefs::{DimensionInput, Prefs, control};
    let d = Prefs::default();
    assert_eq!((d.dimension_input, d.dimension_step_mm, d.dimension_step_deg), (DimensionInput::View, 1.0, 1.0));
    let old: Prefs = serde_json::from_value(json!({})).unwrap();
    assert_eq!(old.dimension_input, DimensionInput::View, "saved preferences without it keep the box");
    let read = crate::prefs::lenient(&json!({"dimension_input": "sideways", "dimension_step_mm": 2.0}));
    assert_eq!((read.dimension_input, read.dimension_step_mm), (DimensionInput::View, 2.0), "an unknown choice costs only itself");
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    for refused in [
        json!({"dimension_input": "sideways"}),
        json!({"dimension_step_mm": 0.0}),
        json!({"dimension_step_mm": 5000.0}),
        json!({"dimension_step_deg": 0.0}),
        json!({"dimension_step_deg": 200.0}),
    ] {
        assert!(control(&mut app, &refused).is_err(), "{refused}");
    }
    assert_eq!(app.preferences, Prefs::default(), "a refusal changes nothing");
    control(&mut app, &json!({"open": "Sketch", "dimension_input": "window", "dimension_step_mm": 0.5, "dimension_step_deg": 15.0})).unwrap();
    control(&mut app, &json!({"button": "apply"})).unwrap();
    let mut other = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    other.load_prefs(&app.prefs());
    assert_eq!(
        (other.preferences.dimension_input, other.preferences.dimension_step_mm, other.preferences.dimension_step_deg),
        (DimensionInput::Window, 0.5, 15.0)
    );
    control(&mut app, &json!({"button": "defaults"})).unwrap();
    assert_eq!(
        (app.preferences.dimension_input, app.preferences.dimension_step_mm, app.preferences.dimension_step_deg),
        (DimensionInput::View, 1.0, 1.0)
    );
    control(&mut app, &json!({"button": "cancel"})).unwrap();
    assert_eq!(
        (app.preferences.dimension_input, app.preferences.dimension_step_mm, app.preferences.dimension_step_deg),
        (DimensionInput::Window, 0.5, 15.0)
    );
}

/// The Sketch page's Dimension values switch is a real control.
#[test]
fn the_sketch_page_switches_dimension_values_to_a_window() {
    let mut h = Harness::new();
    h.call("ui.prefs", json!({"open": "Sketch"}));
    h.frames(4);
    let handle = format!(
        "dialog:{}:{}",
        solidcraft_ui_text::tr_by_id("prefs.dimension_values"),
        solidcraft_ui_text::tr_by_id("prefs.dimension_values_window")
    );
    crate::prefs::reveal_preference(&mut h, &handle);
    h.step(&json!({"click":{"handle": handle}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.preferences.dimension_input, crate::prefs::DimensionInput::Window);
}

#[test]
fn dimension_parameters_use_typing_and_ctrl_space_completion() {
    for (prefix, expected) in [("wid", "width"), ("", "width"), ("d", "d1")] {
        let mut h = line([20., 0.]);
        h.app.run("parameters.add", json!({"name":"width","expression":"25 mm"})).unwrap();
        if prefix == "d" {
            h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
            h.app.run("sketch.dimension", json!({"entities":["l2"],"value":12,"text_at":[6,-16]})).unwrap();
            h.settle();
        }
        place(&mut h, &[[10., 0.]], [10., 6.]);
        let baseline = h.app.session.doc.to_json();
        type_value(&mut h, prefix);
        if prefix.is_empty() {
            h.step(&json!({"key":"Space","cmd":true})).unwrap();
        }
        assert!(h.widget(expected).is_some(), "parameter completion is available for {prefix:?}: {}", h.call("ui.inspect", json!({})));
        h.step(&json!({"key":"Tab"})).unwrap();
        assert!(crate::dim_view::editing(), "accepting completion does not apply the dimension");
        assert_eq!(h.app.session.doc.to_json(), baseline);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!crate::dim_view::editing());
        assert_eq!(h.app.session.doc.params.iter().rev().find(|p| p.model).unwrap().expr, expected);
        crate::dim_view::cancel();
    }
}

#[test]
fn edge_and_endpoint_creation_commit_once_and_undo_restores_exact_design() {
    for (end, picks, at) in [
        ([20., 0.], vec![[10., 0.]], [10., 5.]),
        ([20., 0.], vec![[0., 0.], [20., 0.]], [10., 5.]),
        ([0., 20.], vec![[0., 0.], [0., 20.]], [-5., 10.]),
        ([12., 16.], vec![[0., 0.], [12., 16.]], [-5., 12.]),
    ] {
        let mut h = line(end);
        let original = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        place(&mut h, &picks, at);
        assert_eq!(h.app.session.doc.to_json(), original);
        assert_eq!(h.app.session.undo.len(), undo);
        type_value(&mut h, "30 mm");
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!crate::dim_view::editing());
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(
            (sk.point(sk.resolve_point("l1.start").unwrap()).unwrap().dist(sk.point(sk.resolve_point("l1.end").unwrap()).unwrap()) - 30.).abs()
                < 1e-6
        );
        assert!(sk.constraints.iter().any(|c| c.param.is_some()));
        let accepted = h.app.session.doc.to_json();
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), original);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), accepted);
    }
}
#[test]
fn escape_invalid_correction_and_seed_enter_do_not_create_partial_dimensions() {
    let mut h = line([20., 0.]);
    let original = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    place(&mut h, &[[10., 0.]], [10., 5.]);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.doc.to_json(), original);
    assert_eq!(h.app.session.undo.len(), undo);
    place(&mut h, &[[0., 0.], [20., 0.]], [10., 5.]);
    type_value(&mut h, "unknown_length + 5 mm");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(crate::dim_view::editing());
    assert_eq!(h.app.session.doc.to_json(), original);
    assert_eq!(h.app.session.undo.len(), undo);
    type_value(&mut h, "25 mm");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    place(&mut h, &[[10., 0.]], [10., 5.]);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(!crate::dim_view::editing());
}
#[test]
fn switching_documents_cancels_creation_and_existing_parameter_edit_is_separate() {
    let mut h = line([20., 0.]);
    let original = h.app.session.doc.to_json();
    place(&mut h, &[[10., 0.]], [10., 5.]);
    h.call("ui.documents", json!({"action":"new"}));
    assert!(!crate::dim_view::editing());
    h.call("ui.documents", json!({"action":"switch","index":0}));
    assert_eq!(h.app.session.doc.to_json(), original);
    place(&mut h, &[[10., 0.]], [10., 5.]);
    h.step(&json!({"key":"Enter"})).unwrap();
    let undo = h.app.session.undo.len();
    crate::dim_view::edit_param(&h.app, "d1");
    h.settle();
    type_value(&mut h, "24 mm");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.param("d1").unwrap().expr.starts_with("20"));
}

#[test]
fn rectangle_side_and_fixed_origin_line_dimensions_preserve_other_constraints() {
    for edge in [false, true] {
        let mut h = line([20., 0.]);
        h.app.run("sketch.constraint.fix", json!({"entity":"l1.start"})).unwrap();
        h.settle();
        let original = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let picks = if edge { vec![[10., 0.]] } else { vec![[0., 0.], [20., 0.]] };
        place(&mut h, &picks, [10., 5.]);
        type_value(&mut h, "30 mm");
        h.step(&json!({"key":"Enter"})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(sk.point(sk.resolve_point("l1.start").unwrap()).unwrap().len() < 1e-8, "fixed origin remains fixed");
        assert!((sk.point(sk.resolve_point("l1.end").unwrap()).unwrap().x - 30.).abs() < 1e-6);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), original);
    }
    for (picks, at) in
        [(vec![[0., 0.], [0., 10.]], [-5., 5.]), (vec![[0., 5.]], [-5., 5.]), (vec![[20., 0.], [20., 10.]], [25., 5.]), (vec![[20., 5.]], [25., 5.])]
    {
        let mut h = Harness::new();
        crate::dim_view::cancel();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.;
        h.app.cam.target = cad_values::Vec3::new(10., 5., 0.);
        h.settle();
        let baseline = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        place(&mut h, &picks, at);
        type_value(&mut h, "12 mm");
        h.step(&json!({"key":"Enter"})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let solved = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        // The sketch's first dimension scales it (#1365): 20 × 10 becomes 24 × 12.
        assert!((solved.profiles[0].area - 288.).abs() < 1e-5, "the first dimension scales the rectangle: {}", solved.profiles[0].area);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), baseline);
    }
}

/// With the Sketch preference off, the first dimension sizes only what it measures (#4109).
#[test]
fn the_first_dimension_scales_the_drawing_unless_the_preference_is_off() {
    for (scales, side) in [true, false].into_iter().flat_map(|s| [2_f64, 30., 500.].map(|v| (s, v))) {
        let mut h = Harness::new();
        crate::dim_view::cancel();
        assert!(h.app.preferences.first_dimension_scales, "on by default (#1365)");
        h.app.preferences.first_dimension_scales = scales;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.;
        h.app.cam.target = cad_values::Vec3::new(10., 5., 0.);
        h.settle();
        place(&mut h, &[[10., 0.]], [10., -5.]);
        type_value(&mut h, &format!("{side} mm"));
        h.step(&json!({"key":"Enter"})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let area = state.sketch(h.app.session.active_sketch.unwrap()).unwrap().profiles[0].area;
        // On: 20 × 10 scales to side × side / 2. Off: only the side changes, side × 10.
        let want: f64 = if scales { side * side / 2. } else { side * 10. };
        assert!((area - want).abs() < 1e-6 * want.max(1.), "scales: {scales}, side {side}, area {area}");
    }
}

/// #11043: a rectangle drawn away from the origin keeps its middle when the first dimension
/// scales it; the Sketch preference scales it about the origin, as before.
#[test]
fn the_first_dimension_scales_a_free_drawing_about_its_middle_unless_the_preference_says_origin() {
    for about_origin in [false, true] {
        let mut h = Harness::new();
        crate::dim_view::cancel();
        assert!(!h.app.preferences.first_dimension_scales_about_origin, "off by default (#11043)");
        h.app.preferences.first_dimension_scales_about_origin = about_origin;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[20,10],"p1":[40,20]})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.;
        h.app.cam.target = cad_values::Vec3::new(30., 15., 0.);
        h.settle();
        place(&mut h, &[[30., 10.]], [30., 5.]);
        type_value(&mut h, "40 mm");
        h.step(&json!({"key":"Enter"})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let corners: Vec<_> = sketch.points.iter().filter(|p| !p.fixed).map(|p| p.pos).collect();
        assert_eq!(corners.len(), 4);
        let middle = corners.iter().fold(cad_values::Vec2::ZERO, |m, &p| m + p * 0.25);
        // Scaled 2×: about (30, 15) the middle stays; about the origin it doubles.
        let want = if about_origin { cad_values::Vec2::new(60., 30.) } else { cad_values::Vec2::new(30., 15.) };
        assert!(middle.dist(want) < 1e-6, "about origin {about_origin}: middle {middle:?}");
    }
}

#[test]
fn pending_second_nested_plane_uses_world_picks_but_one_local_dimension() {
    use cad_values::Vec2;
    crate::dim_view::cancel();
    let mut h = Harness::new();
    let parent = h.app.run("component.create", json!({"name":"Assembly"})).unwrap();
    let parent_component = parent["component"].as_u64().unwrap();
    let first = parent["occurrence"].as_u64().unwrap();
    let child = h.app.run("component.create", json!({"name":"Part"})).unwrap();
    let component = child["component"].as_u64().unwrap();
    let leaf = child["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component":parent_component})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":second,"translate":[20,30,40],"axis":[1,0,0],"angle":"35 deg","capture":true})).unwrap();
    h.app.run("component.activate", json!({"component":component,"occurrence":leaf,"path":[second,leaf]})).unwrap();
    h.app.run("browser.visibility", json!({"paths":[[first]],"visible":false})).unwrap();
    let sid = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    // The 2D producer uses sketch-local coordinates; pointer picks below use placed world coordinates.
    h.app.run("sketch.line", json!({"points":[[0,0],[20,0]]})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":second,"translate":[25,32,40],"axis":[1,0,0],"angle":"35 deg","capture":false})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 90.;
    let plane = h.app.session.world_state().unwrap().sketch(sid).unwrap().plane;
    h.app.cam.target = plane.to_world(Vec2::new(10., 0.));
    h.settle();
    let baseline = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let pending = h.app.session.pending_moves.clone();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    for p in [Vec2::ZERO, Vec2::new(20., 0.), Vec2::new(10., 5.)] {
        let w = plane.to_world(p);
        h.step(&json!({"click":{"world":[w.x,w.y,w.z]}})).unwrap();
    }
    assert!(crate::dim_view::editing());
    assert_eq!(h.app.session.doc.to_json(), baseline);
    type_value(&mut h, "30 mm");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.active_occurrence_path, Some(vec![second, leaf]));
    assert_eq!(h.app.session.pending_moves, pending);
    let state = h.app.session.model.state();
    let sk = &state.sketch(sid).unwrap().sketch;
    assert!(
        (sk.point(sk.resolve_point("l1.start").unwrap()).unwrap().dist(sk.point(sk.resolve_point("l1.end").unwrap()).unwrap()) - 30.).abs() < 1e-6
    );
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), baseline);
    assert_eq!(h.app.session.pending_moves, pending);
    h.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(h.app.session.pending_moves, pending);
    assert_eq!(h.app.session.active_occurrence_path, Some(vec![second, leaf]));
}

#[test]
fn invalid_zero_negative_failed_open_leave_no_dimension_and_left_click_outside_accepts() {
    let mut h = line([20., 0.]);
    let baseline = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    for invalid in ["0 mm", "-2 mm"] {
        place(&mut h, &[[10., 0.]], [10., 5.]);
        type_value(&mut h, invalid);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(crate::dim_view::editing());
        assert_eq!(h.app.session.doc.to_json(), baseline);
        assert_eq!(h.app.session.undo.len(), undo);
        h.step(&json!({"key":"Escape"})).unwrap();
    }
    place(&mut h, &[[10., 0.]], [10., 5.]);
    assert!(h.app.run("doc.open", json!({"path":"missing-dimension-draft-design.solidcraft"})).is_err());
    assert!(crate::dim_view::editing(), "failed replacement must preserve the draft");
    assert_eq!(h.app.session.doc.to_json(), baseline);
    type_value(&mut h, "25 mm");
    h.frames(8);
    h.step(&json!({"click":{"world":[12,-10,0]}})).unwrap();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.undo.len(), undo + 1, "left-clicking outside accepts the dimension");
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let dim = sk.constraints.iter().find(|c| c.param.is_some()).unwrap();
    assert!((dim.kind.value().unwrap() - 25.).abs() < 1e-6);

    // Type-first pinned flow: picking a line, pinning the text, typing a value, then left-clicking
    // outside also commits the typed dimension without starting a spurious pick on that click.
    let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false}))], [10., 0.]);
    let dims = dimension_count(&h);
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    assert_live(&h);
    h.step(&json!({"click":{"world":[10,-7,0]}})).unwrap();
    assert!(crate::dim_view::editing());
    assert_eq!(crate::dim_view::live(), None);
    keys(&mut h, "17");
    h.frames(8);
    h.step(&json!({"click":{"world":[12,12,0]}})).unwrap();
    assert!(!crate::dim_view::editing());
    let new = added(&h, dims);
    assert_eq!(new.len(), 1);
    assert!((new[0].kind.value().unwrap() - 17.).abs() < 1e-6);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.picks.len())), Some(("sketch.dimension", 0)));
    crate::dim_view::cancel();
}

#[test]
fn dimension_to_fillet_virtual_sharp_keeps_the_arc_and_fixed_origin() {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,20],[20,20]],"ids":["riser","top"]})).unwrap();
    h.app.run("sketch.constraint.fix", json!({"entity":"riser.start"})).unwrap();
    h.app.run("sketch.constraint.horizontal_vertical", json!({"line":"riser","mode":"vertical"})).unwrap();
    h.app.run("sketch.constraint.horizontal_vertical", json!({"line":"top","mode":"horizontal"})).unwrap();
    // An existing width requires the fillet's retained virtual sharp. Add an independent
    // height through the visible corner while preserving that width and the fillet arc.
    h.app.run("sketch.dimension", json!({"entities":["top"],"value":20})).unwrap();
    let fillet = h.app.run("sketch.fillet", json!({"point":"riser.end","radius":5})).unwrap();
    let corner = fillet["virtual_corners"][0].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 90.;
    h.app.cam.target = cad_values::Vec3::new(5., 10., 0.);
    h.settle();
    let baseline = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    place(&mut h, &[[0., 0.], [0., 20.]], [-5., 10.]);
    type_value(&mut h, "30 mm");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let state = h.app.session.world_state().unwrap();
    let solved = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!(solved.report.ok());
    let sk = &solved.sketch;
    assert!((sk.point(sk.point_index(&corner).unwrap()).unwrap().y - 30.).abs() < 1e-6);
    assert!(sk.point(sk.resolve_point("riser.start").unwrap()).unwrap().len() < 1e-8);
    assert!(sk.curves.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::CurveKind::Arc { .. })), "the dimension retains the fillet arc");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), baseline);
}

/// While a new dimension's value is typed, a committed dimension moves with the sketch drawn at
/// that value and is picked where it is drawn; the draft is no hit target, and Esc puts it back.
#[test]
fn a_committed_dimension_moves_with_the_typed_preview_and_is_picked_where_drawn() {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]})).unwrap();
    let width = h.app.run("sketch.dimension", json!({"entities":["l3"],"value":20})).unwrap()["param"].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 80.;
    h.app.cam.target = cad_values::Vec3::new(10., 5., 0.);
    h.settle();
    let at = crate::dim_view::text_at(&width).unwrap();
    let drawn = crate::dim_view::drawn();
    let baseline = h.app.session.doc.to_json();
    place(&mut h, &[[0., 0.], [0., 10.]], [-5., 5.]);
    type_value(&mut h, "12 mm");
    h.settle();
    // The sketch is drawn at the typed height, so the width on the top side is drawn, and
    // picked, 2 mm higher; the draft itself is no hit target.
    let [_, top] = h.at(&json!({"world":[10,12,0]})).unwrap();
    let [_, was] = h.at(&json!({"world":[10,10,0]})).unwrap();
    let moved = crate::dim_view::text_at(&width).unwrap() - at;
    assert!(moved.x.abs() < 0.5 && (f64::from(moved.y) - (top - was)).abs() < 0.5, "the width follows its side: {moved:?}");
    let ids = |d: Vec<(String, egui::Pos2)>| d.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    assert_eq!(ids(crate::dim_view::drawn()), ids(drawn.clone()), "draft annotations must not become committed hit targets");
    assert_eq!(h.app.session.doc.to_json(), baseline);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert_eq!(crate::dim_view::drawn(), drawn);
}

#[test]
fn inch_dimension_entry_survives_unit_changes_undo_and_reopen() {
    let mut h = line([25.4, 0.]);
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    place(&mut h, &[[12.7, 0.]], [12.7, 8.]);
    type_value(&mut h, "1.2345");
    h.step(&json!({"key":"Enter"})).unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    h.settle();
    crate::dim_view::edit_param(&h.app, "d1");
    h.settle();
    type_value(&mut h, "1.3456");
    h.step(&json!({"key":"Enter"})).unwrap();
    let edited = h.app.session.world_state().unwrap();
    let edited = &edited.sketch(sketch).unwrap().sketch;
    assert!(edited.constraints.iter().any(|c| c.kind.value().is_some_and(|v| (v - 1.3456 * 25.4).abs() < 1e-6)));
    h.app.run("edit.undo", json!({})).unwrap();
    let before = h.app.session.world_state().unwrap().sketch(sketch).unwrap().sketch.clone();
    let c = before.constraints.iter().find(|c| c.param.is_some()).unwrap();
    let p = h.app.session.doc.param(c.param.as_deref().unwrap()).unwrap();
    assert_eq!(crate::dim_view::label(&c.kind, Some(&p.expr), false, "in", 2, 1), "1.2345 in");
    assert!((c.kind.value().unwrap() - 31.3563).abs() < 1e-6);
    h.app.run("document.units", json!({"units":"mm"})).unwrap();
    assert_eq!(h.app.session.world_state().unwrap().sketch(sketch).unwrap().sketch, before);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.units, "in");
    let doc = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
    let reopened = solidcraft_engine::Session::new(doc);
    assert_eq!(reopened.doc.units, "in");
    assert_eq!(reopened.world_state().unwrap().sketch(sketch).unwrap().sketch, before);
    crate::dim_view::cancel();
}

/// Placing the dimension of two unaligned points across from them, on either side, gives the
/// distance between them; pulled past an end, up or down from it gives the horizontal distance
/// and sideways the vertical one (#257, #7295).
#[test]
fn placing_a_two_point_dimension_picks_horizontal_vertical_or_aligned() {
    // What each placement fixes at 10 mm: the X span, the Y span, or the length.
    let spans = |a: cad_values::Vec2, b: cad_values::Vec2| [(b.x - a.x).abs(), (b.y - a.y).abs(), a.dist(b)];
    for (at, measured) in
        [([6., 25.], 0), ([8., 26.], 0), ([-10., 1.], 1), ([22., 14.], 1), ([10., 4.], 2), ([-6., 22.], 2), ([2., 20.], 2), ([15., 4.], 2)]
    {
        let mut h = line([12., 16.]);
        place(&mut h, &[[0., 0.], [12., 16.]], at);
        type_value(&mut h, "10 mm");
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!crate::dim_view::editing());
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let a = sk.point(sk.resolve_point("l1.start").unwrap()).unwrap();
        let b = sk.point(sk.resolve_point("l1.end").unwrap()).unwrap();
        let spans = spans(a, b);
        assert!((spans[measured] - 10.0).abs() < 1e-6, "placed at {at:?}: {a:?} {b:?}");
        // The sketch's first dimension scales it (#1365): the other span keeps its proportion.
        if measured < 2 {
            let drawn = [12.0, 16.0];
            let other = drawn[1 - measured] * 10.0 / drawn[measured];
            assert!((spans[1 - measured] - other).abs() < 1e-6, "placed at {at:?}: {a:?} {b:?}");
        }
    }
}

/// A dimension that would over-constrain the sketch is placed as a driven (reference) one
/// instead of failing: added with no parameter or value editor, and removed again by one
/// undo (#320).
#[test]
fn an_over_constraining_dimension_is_placed_as_a_driven_one() {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"20 mm"})).unwrap();
    h.settle();
    let original = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let params = h.app.session.doc.params.len();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    h.step(&json!({"move":{"world":[10,6,0]}})).unwrap();
    h.settle();
    assert_eq!(crate::dim_view::drawn().len(), 1, "the preview is not a selectable dimension");
    h.step(&json!({"click":{"world":[10,6,0]}})).unwrap();
    assert!(!crate::dim_view::editing(), "a driven dimension has no value to edit");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.doc.params.len(), params, "a driven dimension adds no parameter");
    let state = h.app.session.world_state().unwrap();
    let solved = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!(solved.report.ok());
    let dims: Vec<_> = solved.sketch.constraints.iter().filter(|c| c.kind.is_dimension()).collect();
    assert_eq!(dims.len(), 2);
    assert_eq!(dims.iter().filter(|c| c.driven && c.param.is_none()).count(), 1, "{dims:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), original);
}

/// The parallel relation carries the angle across to the second line. The distance
/// between the lines is a separate dimension and must keep driving.
#[test]
fn a_new_angle_can_drive_both_parallel_lines() {
    let mut h = line([20., 20.]);
    h.app.preferences.dimension_input = crate::prefs::DimensionInput::Window;
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.app.run("sketch.dimension", json!({"entities":["l1"],"type":"angle","value":"45 deg","text_at":[14,4]})).unwrap();
    // A horizontal shift of 3√2 gives the 45° lines a perpendicular gap of 3 mm.
    let dx = 3. * std::f64::consts::SQRT_2;
    h.app.run("sketch.line", json!({"points":[[5. + dx,5],[20. + dx,20]],"infer":false})).unwrap();
    h.app.run("sketch.constraint.parallel", json!({"a":"l1","b":"l2"})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l1","l2"],"type":"distance","value":"3 mm","text_at":[15,23]})).unwrap();
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    for p in [[9. + dx, 9., 0.], [3., 0., 0.], [25., 6., 0.]] {
        h.step(&json!({"move":{"world":p}})).unwrap();
        h.step(&json!({"click":{"world":p}})).unwrap();
    }
    let placed = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let modules = h.call("ui.describe", json!({}))["result"]["modules"].as_array().unwrap().clone();
    let module = modules.iter().find(|m| m["role"] == "notices").unwrap();
    let switch = module["root"]["kind"]["feed"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|n| n["kind"]["notice"]["actions"].as_array().unwrap())
        .find(|a| a["id"].as_str().unwrap().ends_with("/make_driving"))
        .expect("offer to switch from d1");
    let activate = |h: &mut Harness| {
        h.call_queued("ui.intent", json!({"node":switch["id"],"instance":module["instance"],"act":"activate","phase":"commit"}))
            .0["result"]["results"][0]["outcome"].clone()
    };
    assert_eq!(activate(&mut h), "handled");
    assert!(crate::dim_view::editing(), "{:?}", h.app.status);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    type_value(&mut h, "30 deg");
    h.step(&json!({"key":"Enter"})).unwrap();

    let state = crate::open_meshing::session_world(&h.app.session);
    let solved = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!(solved.report.ok());
    let dims: Vec<_> = solved.sketch.constraints.iter().filter(|c| c.kind.is_dimension()).collect();
    let [old, gap, new] = dims.as_slice() else { panic!("{dims:?}") };
    assert!(old.driven && old.driven_param.as_deref() == Some("d1"));
    assert!(!gap.driven && (gap.kind.value().unwrap() - 3.).abs() < 1e-6);
    assert!(!new.driven && new.param.is_some());
    for angle in [old, new] {
        assert!((angle.kind.value().unwrap().to_degrees() - 30.).abs() < 1e-6, "{angle:?}");
    }
    h.app.run("edit.undo", json!({})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), placed);
    // The same notice cannot act again, even after undo restores the sketch.
    assert_eq!(activate(&mut h), "unroutable");
    assert_eq!(h.app.session.doc.to_json(), placed);
}

#[test]
fn a_duplicate_dimension_cannot_replace_a_formula_or_a_shared_parameter() {
    for shared in [false, true] {
        let mut h = line([20., 0.]);
        let value = if shared { "20 mm" } else { "2 * 10 mm" };
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":value})).unwrap();
        if shared {
            h.app.run("sketch.line", json!({"points":[[0,-10],[20,-10]],"infer":false})).unwrap();
            h.app.run("sketch.dimension", json!({"entities":["l2"],"value":"d1"})).unwrap();
        }
        h.settle();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
        h.step(&json!({"move":{"world":[10,6,0]}})).unwrap();
        h.settle();
        h.step(&json!({"click":{"world":[10,6,0]}})).unwrap();
        assert!(h.app.status.as_ref().unwrap().0.contains("driven"));
        assert!(crate::dim_view::DrivingOffer::current(&h.app).is_none());
    }
}

/// A dimension placed while a constraint fixed what it measures is driven; once that constraint
/// is deleted, a double-click opens its value, and the value makes it driving, in one undo step
/// (#10018). While the constraint holds it stays read-only, and a value refused leaves it driven.
#[test]
fn a_driven_dimension_nothing_fixes_any_more_takes_a_value() {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"20 mm","text_at":[10,6]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":15})).unwrap();
    // The circle's centre is on the origin and the line's end on the circle: its size is fixed.
    let coincident = h.app.run("sketch.constraint.coincident", json!({"a":"l1.end","b":"c1"})).unwrap()["constraint"].as_str().unwrap().to_owned();
    h.app.run("sketch.dimension", json!({"entities":["c1"],"driven":true,"text_at":[-14,14]})).unwrap();
    h.settle();
    let sketch = h.app.session.active_sketch.unwrap();
    let dim = |h: &Harness| {
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sketch).unwrap().sketch;
        sk.constraints
            .iter()
            .find(|c| {
                matches!(
                    c.kind,
                    solidcraft_engine::sketch::ConstraintKind::Diameter { .. } | solidcraft_engine::sketch::ConstraintKind::Radius { .. }
                )
            })
            .cloned()
            .unwrap()
    };
    let id = dim(&h).id;
    assert!(dim(&h).driven && dim(&h).param.is_none(), "{:?}", dim(&h));
    let double_click = |h: &mut Harness| {
        h.frames(40);
        h.step(&json!({"click":{"dimension":id},"double":true})).unwrap();
    };

    // The Coincident still fixes the circle: the dimension only measures.
    let fixed = h.app.session.doc.to_json();
    double_click(&mut h);
    assert!(!crate::dim_view::editing(), "a dimension the sketch determines has no value to edit");
    assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains("driven")), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.to_json(), fixed);

    // Without it, the value opens at what the dimension measures, named as the parameter it gets.
    h.app.run("sketch.delete", json!({"entities":[coincident]})).unwrap();
    h.settle();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let name = h.app.session.doc.next_d_name();
    let measured = dim(&h).kind.value().unwrap();
    double_click(&mut h);
    assert!(crate::dim_view::editing(), "{:?}", h.app.status);
    assert!(h.widget(&format!("Dimension: {name}")).is_some(), "{}", h.call("ui.inspect", json!({})));

    // A value the design refuses leaves it driven, and the design and its history as they were.
    type_value(&mut h, "nosuch * 2");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(crate::dim_view::editing(), "a refused value keeps the box open");
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);

    // A value it takes makes it driving at that value.
    type_value(&mut h, "30");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    let driving = dim(&h);
    assert!(!driving.driven && driving.param.as_deref() == Some(name.as_str()), "{driving:?}");
    let value = driving.kind.value().unwrap();
    assert!((value - 30.0).abs() < 1e-6 && (measured - 30.0).abs() > 1.0, "{measured} → {value}");
    assert!(crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().report.ok());

    // One undo step puts the driven dimension back.
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    crate::dim_view::cancel();
}

// ---- Type-first: D, click, type, Enter ----

/// A sketch with `setup` drawn, the Top view centred on `centre`, and the Dimension tool on.
fn sketch_with(setup: &[(&str, serde_json::Value)], centre: [f64; 2]) -> Harness {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    for (cmd, params) in setup {
        h.app.run(cmd, params.clone()).unwrap();
    }
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 80.0;
    h.app.cam.target = cad_values::Vec3::new(centre[0], centre[1], 0.0);
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h
}

/// Type as a keyboard does: each character is a key press with its text in the same frame,
/// so a letter that is also a tool shortcut reaches the shortcuts too.
fn keys(h: &mut Harness, text: &str) {
    for ch in text.chars() {
        let key = egui::Key::from_name(&ch.to_ascii_uppercase().to_string());
        let modifiers = egui::Modifiers::default();
        if let Some(key) = key {
            h.app.synthetic.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
        }
        h.app.synthetic.push(egui::Event::Text(ch.to_string()));
        if let Some(key) = key {
            h.app.synthetic.push(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
        }
        h.frames(1);
    }
    h.settle();
}

fn solved(h: &Harness) -> solidcraft_engine::sketch::Sketch {
    let state = h.app.session.world_state().unwrap();
    state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.clone()
}

/// The dimensions added since `before` (constraints with a parameter or a value).
fn added(h: &Harness, before: usize) -> Vec<solidcraft_engine::sketch::Constraint> {
    solved(h).constraints.into_iter().filter(|c| c.kind.is_dimension()).skip(before).collect()
}

fn dimension_count(h: &Harness) -> usize {
    solved(h).constraints.iter().filter(|c| c.kind.is_dimension()).count()
}

/// The value took the keyboard straight after the pick that determined the dimension.
fn assert_live(h: &Harness) {
    assert!(crate::dim_view::editing(), "the pick opens the value at once");
    assert_eq!(crate::dim_view::live(), Some(false));
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")));
}

/// #26202: the side of a circle the Dimension tool's click is on picks the edge the dimension
/// goes to: the half that faces the other pick is its near edge, the half that faces away its far
/// edge. Two circles clicked on their far sides give the overall extent; a line and the far side
/// of a circle the distance to its far edge; near sides the gap, as before.
#[test]
fn clicks_on_the_far_side_of_circles_dimension_to_their_far_edges() {
    use solidcraft_engine::sketch::{ConstraintKind as K, TwoCircles};
    let circles = [("sketch.circle.center", json!({"center":[0,0],"radius":5})), ("sketch.circle.center", json!({"center":[20,0],"radius":3}))];
    let line_circle =
        [("sketch.line", json!({"points":[[-10,-10],[30,-10]],"infer":false})), ("sketch.circle.center", json!({"center":[10,5],"radius":5}))];
    type Check = fn(&K) -> bool;
    let cases: [(&[(&str, serde_json::Value)], [f64; 2], [[f64; 2]; 2], Check); 4] = [
        // Centres 20 apart, radii 5 and 3: far edges 28 apart, near edges 12.
        (
            &circles,
            [10., 0.],
            [[-5., 0.], [23., 0.]],
            |k| matches!(k, K::CircleCircleDistance { value, circles: TwoCircles::Overall, .. } if (value - 28.).abs() < 1e-6),
        ),
        (
            &circles,
            [10., 0.],
            [[5., 0.], [17., 0.]],
            |k| matches!(k, K::CircleCircleDistance { value, circles: TwoCircles::Apart, .. } if (value - 12.).abs() < 1e-6),
        ),
        (
            &circles,
            [10., 0.],
            [[-5., 0.], [17., 0.]],
            |k| matches!(k, K::CircleCircleDistance { value, circles: TwoCircles::FarA, .. } if (value - 22.).abs() < 1e-6),
        ),
        // The centre 15 above the line, radius 5: its top is 20 from the line.
        (
            &line_circle,
            [10., 0.],
            [[0., -10.], [10., 10.]],
            |k| matches!(k, K::LineCircleDistance { value, far: true, .. } if (value - 20.).abs() < 1e-6),
        ),
    ];
    for (setup, centre, picks, check) in cases {
        let mut h = sketch_with(setup, centre);
        let dims = dimension_count(&h);
        for p in &picks {
            h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
        }
        assert_live(&h);
        h.step(&json!({"move":{"world":[centre[0],centre[1] + 12.0,0]}})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        let new = added(&h, dims);
        assert_eq!(new.len(), 1, "{picks:?}: {new:?}");
        assert!(check(&new[0].kind), "{picks:?}: {:?}", new[0].kind);
    }
}

/// As for two points, moving the pointer while placing a dimension between two circles chooses
/// how it measures: across from the circles the gap along the line through their centres,
/// pulled past one up or down from it the gap along x, sideways the gap along y. Centres (0, 0)
/// and (20, 12), radii 5 and 3: the near edges are 12 apart along x and 4 along y; clicked on
/// their far sides, 28 apart along x.
#[test]
fn moving_the_text_of_a_dimension_between_circles_picks_horizontal_vertical_or_aligned() {
    use solidcraft_engine::sketch::{ConstraintKind as K, LinearAxis as A, TwoCircles};
    let circles = [("sketch.circle.center", json!({"center":[0,0],"radius":5})), ("sketch.circle.center", json!({"center":[20,12],"radius":3}))];
    let u = cad_values::Vec2::new(20.0, 12.0) / cad_geom::det::hypot(20.0, 12.0);
    let (near, far) = ([u * 5.0, cad_values::Vec2::new(20.0, 12.0) - u * 3.0], [-u * 5.0, cad_values::Vec2::new(20.0, 12.0) + u * 3.0]);
    let aligned = cad_geom::det::hypot(20.0, 12.0) - 8.0;
    for (picks, at, axis, circles_are, want) in [
        (near, [4., 16.], A::Aligned, TwoCircles::Apart, aligned),
        (near, [22., 20.], A::Horizontal, TwoCircles::Apart, 12.0),
        (near, [30., 14.], A::Vertical, TwoCircles::Apart, 4.0),
        (far, [26., 22.], A::Horizontal, TwoCircles::Overall, 28.0),
    ] {
        let mut h = sketch_with(&circles, [10., 6.]);
        let dims = dimension_count(&h);
        for p in picks {
            h.step(&json!({"click":{"world":[p.x,p.y,0]}})).unwrap();
        }
        assert_live(&h);
        h.step(&json!({"move":{"world":[at[0],at[1],0]}})).unwrap();
        h.settle();
        let preview = crate::dim_view::draft_preview().map(|(expr, c, _)| (expr, c.kind));
        h.step(&json!({"key":"Enter"})).unwrap();
        let new = added(&h, dims);
        assert_eq!(new.len(), 1, "{at:?}: {new:?} (preview {preview:?})");
        assert!(
            matches!(new[0].kind, K::CircleCircleDistance { value, circles, axis: a, .. }
                if a == axis && circles == circles_are && (value - want).abs() < 1e-5),
            "{at:?}: {:?} (preview {preview:?})",
            new[0].kind
        );
    }
}

/// From a point, the Dimension tool measures to the edge of the circle that was clicked, aligned,
/// horizontal or vertical as the text is placed, and Enter adds what the preview shows. The
/// circle has radius 5 and its centre at (20, 12) from the point (0, 0). Its near and far halves
/// face along (20, 12); along x the edges are at 15 and 25, along y at 7 and 17. Then the centre
/// is at (3, 20), above the point: a click on its right or left side gives the edge at 8 or −2.
#[test]
fn a_point_dimensions_to_the_clicked_edge_of_a_circle_along_the_axis_the_text_picks() {
    use solidcraft_engine::sketch::{ConstraintKind as K, LinearAxis as A};
    let apart = cad_geom::det::hypot(20.0, 12.0);
    let u = cad_values::Vec2::new(20.0, 12.0) / apart;
    let (near, far) = ([20.0 - 5.0 * u.x, 12.0 - 5.0 * u.y], [20.0 + 5.0 * u.x, 12.0 + 5.0 * u.y]);
    let (slanted, above) = ([20., 12.], [3., 20.]);
    for (centre, click, at, axis, want) in [
        (slanted, near, [4., 14.], A::Aligned, apart - 5.0),
        (slanted, far, [4., 14.], A::Aligned, apart + 5.0),
        (slanted, near, [24., 24.], A::Horizontal, 15.0),
        (slanted, far, [28., 25.], A::Horizontal, 25.0),
        (slanted, near, [34., 14.], A::Vertical, 7.0),
        (slanted, far, [-8., 1.], A::Vertical, 17.0),
        (above, [8., 20.], [4., 30.], A::Horizontal, 8.0),
        (above, [-2., 20.], [4., 30.], A::Horizontal, 2.0),
    ] {
        for circle_first in [false, true] {
            let setup = [("sketch.point", json!({"point": [0, 0], "id": "pt"})), ("sketch.circle.center", json!({"center": centre, "radius": 5}))];
            let mut h = sketch_with(&setup, [10., 10.]);
            let dims = dimension_count(&h);
            let mut clicks = [[0., 0.], click];
            if circle_first {
                clicks.reverse();
            }
            for p in clicks {
                h.step(&json!({"click": {"world": [p[0], p[1], 0]}})).unwrap();
            }
            assert_live(&h);
            h.step(&json!({"move": {"world": [at[0], at[1], 0]}})).unwrap();
            h.settle();
            let preview = crate::dim_view::draft_preview().map(|(_, c, _)| c.kind).unwrap();
            h.step(&json!({"key": "Enter"})).unwrap();
            let new = added(&h, dims);
            assert_eq!(new.len(), 1, "{click:?} {at:?}: {new:?}");
            for kind in [&preview, &new[0].kind] {
                assert!(
                    matches!(kind, K::PointCircleDistance { value, axis: a, .. } if *a == axis && (value - want).abs() < 1e-5),
                    "{click:?} {at:?}: {kind:?}, expected {axis:?} {want}"
                );
            }
        }
    }
}

/// A point held on a circle of free radius 5 is 0 from its near edge whatever the radius is, and
/// the diameter from its far one. Clicking the far edge gives a dimension that drives: 14 makes
/// the radius 7.
#[test]
fn a_point_on_a_circle_dimensions_to_its_far_edge_and_drives_the_radius() {
    use solidcraft_engine::sketch::ConstraintKind as K;
    let setup = [
        ("sketch.circle.center", json!({"center": [20, 12], "radius": 5})),
        ("sketch.point", json!({"point": [15, 12], "id": "pt"})),
        ("sketch.constraint.coincident", json!({"a": "pt", "b": "c1"})),
    ];
    let mut h = sketch_with(&setup, [10., 10.]);
    let dims = dimension_count(&h);
    for p in [[15., 12.], [25., 12.]] {
        h.step(&json!({"click": {"world": [p[0], p[1], 0]}})).unwrap();
    }
    assert_live(&h);
    keys(&mut h, "14");
    h.step(&json!({"key": "Enter"})).unwrap();
    let new = added(&h, dims);
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(!new[0].driven && matches!(new[0].kind, K::PointCircleDistance { value, far: true, .. } if (value - 14.0).abs() < 1e-6), "{new:?}");
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!((sk.radius(sk.curve_index("c1").unwrap()).unwrap() - 7.0).abs() < 1e-6);
}

/// The side of a circle that was clicked counts for a body's round edge, and for a circle of
/// another sketch, as it does for a circle of this sketch. The circle has radius 5 about (20, 15):
/// 20 from the free point, 25 from the centre of the circle of radius 5 in this sketch, and 30
/// from the line. A click at (25, 15), where the extruded circle starts and ends, or just
/// beside it, is on its edge too.
#[test]
fn clicks_pick_the_edge_of_a_body_and_of_another_sketch_by_their_side() {
    use solidcraft_engine::sketch::{ConstraintKind as K, measure_dimension};
    let of_body = [("solid.extrude", json!({"distance": 10})), ("sketch.create", json!({"plane": "XY", "offset": 10}))];
    let of_sketch = [("sketch.create", json!({"plane": "XY"}))];
    let point = ("sketch.point", json!({"point": [4, 3], "id": "pt"}));
    let circle = ("sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    let line = ("sketch.line", json!({"points": [[-10, -10], [-10, 30]], "infer": false}));
    for (then, z) in [(of_body.as_slice(), 10.0), (of_sketch.as_slice(), 0.0)] {
        for (from, clicks, want) in [
            (&point, [[4., 3.], [16., 12.]], 15.0),
            (&point, [[4., 3.], [24., 18.]], 25.0),
            (&point, [[4., 3.], [25., 15.02]], 25.0),
            (&point, [[4., 3.], [25., 14.98]], 25.0),
            (&circle, [[4., 3.], [16., 12.]], 15.0),
            (&circle, [[-4., -3.], [24., 18.]], 35.0),
            (&line, [[-10., 20.], [15., 15.]], 25.0),
            (&line, [[-10., 20.], [25., 15.]], 35.0),
        ] {
            for picks in [clicks, [clicks[1], clicks[0]]] {
                let mut setup = vec![("sketch.circle.center", json!({"center": [20, 15], "radius": 5})), ("sketch.finish", json!({}))];
                setup.extend(then.iter().cloned());
                setup.push(from.clone());
                let mut h = sketch_with(&setup, [5., 8.]);
                let dims = dimension_count(&h);
                for p in picks {
                    h.step(&json!({"click": {"world": [p[0], p[1], z]}})).unwrap();
                }
                assert!(crate::dim_view::editing(), "{picks:?} at {z}: {:?}", h.app.status);
                h.step(&json!({"key": "Enter"})).unwrap();
                let new = added(&h, dims);
                assert_eq!(new.len(), 1, "{picks:?} at {z}: {new:?}");
                assert!(
                    matches!(new[0].kind, K::PointCircleDistance { .. } | K::CircleCircleDistance { .. } | K::LineCircleDistance { .. })
                        && !new[0].driven,
                    "{picks:?} at {z}: {new:?}"
                );
                let got = measure_dimension(&solved(&h), &new[0].kind).unwrap();
                assert!((got - want).abs() < 1e-6, "{picks:?} at {z}: {got}, not {want}");
            }
        }
    }
    // Cancelled, the places of the clicks are forgotten.
    crate::dim_view::note_pick("c1", cad_values::Vec2::new(25.0, 15.0));
    crate::dim_view::cancel();
    assert!(crate::dim_view::picked_at("c1").is_none());
}

/// A value typed before the text is placed stays, and where the text then goes still picks the
/// axis and the clicked edge: typed 30 from the point (0, 0) to the right side of a circle whose
/// centre is above it, text pulled up past it, puts the rightmost point at x = 30.
#[test]
fn a_typed_value_keeps_the_clicked_edge_of_a_circle_when_the_text_moves() {
    use solidcraft_engine::sketch::{ConstraintKind as K, LinearAxis as A};
    let setup = [("sketch.point", json!({"point": [0, 0], "id": "pt"})), ("sketch.circle.center", json!({"center": [3, 20], "radius": 5}))];
    let mut h = sketch_with(&setup, [10., 10.]);
    let dims = dimension_count(&h);
    for p in [[0., 0.], [8., 20.]] {
        h.step(&json!({"click": {"world": [p[0], p[1], 0]}})).unwrap();
    }
    assert_live(&h);
    keys(&mut h, "30");
    h.step(&json!({"move": {"world": [4, 30, 0]}})).unwrap();
    h.settle();
    h.step(&json!({"key": "Enter"})).unwrap();
    let new = added(&h, dims);
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(
        matches!(new[0].kind, K::PointCircleDistance { value, far: true, axis: A::Horizontal, .. } if (value - 30.0).abs() < 1e-6),
        "{:?}",
        new[0].kind
    );
}

/// Along x or y, a click picks a circle's edge by which side of its centre it is on: right of
/// it the rightmost point, left of it the leftmost. Circles of radii 5 and 3 at (0, 0) and
/// (4, 20), both clicked on their right side, the text pulled up past the second: the
/// horizontal distance between their right edges, 7 − 5 = 2 (the second's far edge along x).
/// Judged by the half that faces the other circle, both clicks would be near edges, which along
/// x overlap; the dimension would then stay aligned.
#[test]
fn along_x_a_click_right_of_a_circles_centre_picks_its_rightmost_point() {
    use solidcraft_engine::sketch::{ConstraintKind as K, LinearAxis as A, TwoCircles};
    let circles = [("sketch.circle.center", json!({"center":[0,0],"radius":5})), ("sketch.circle.center", json!({"center":[4,20],"radius":3}))];
    let mut h = sketch_with(&circles, [4., 14.]);
    h.app.cam.distance = 120.0;
    h.settle();
    let dims = dimension_count(&h);
    for p in [[5., 0.], [7., 20.]] {
        h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
    }
    assert_live(&h);
    h.step(&json!({"move":{"world":[6,32,0]}})).unwrap();
    h.settle();
    h.step(&json!({"key":"Enter"})).unwrap();
    let new = added(&h, dims);
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(
        matches!(new[0].kind, K::CircleCircleDistance { value, circles: TwoCircles::FarB, axis: A::Horizontal, .. } if (value - 2.0).abs() < 1e-5),
        "{:?}",
        new[0].kind
    );
}

#[test]
fn a_click_that_only_places_the_text_keeps_the_far_edges() {
    use solidcraft_engine::sketch::{ConstraintKind as K, TwoCircles};
    let circles = [("sketch.circle.center", json!({"center":[0,0],"radius":5})), ("sketch.circle.center", json!({"center":[20,0],"radius":3}))];
    let mut h = sketch_with(&circles, [10., 0.]);
    let dims = dimension_count(&h);
    for p in [[-5., 0.], [23., 0.]] {
        h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
    }
    assert_live(&h);
    // On the near side of the first circle: it places the text and picks no edge.
    h.step(&json!({"click":{"world":[5,0,0]}})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    let new = added(&h, dims);
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(
        matches!(new[0].kind, K::CircleCircleDistance { value, circles: TwoCircles::Overall, .. } if (value - 28.).abs() < 1e-6),
        "{:?}",
        new[0].kind
    );
}

#[test]
fn type_first_line_circle_arc_distance_and_angle_commit_one_undo_step_each() {
    use solidcraft_engine::sketch::ConstraintKind as K;
    let line = [("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false}))];
    let circle = [("sketch.circle.center", json!({"center":[10,0],"radius":5}))];
    let arc = [("sketch.arc.center_point", json!({"center":[10,0],"start":[18,0],"sweep":90}))];
    // Two lines joined at a fixed corner: the angle turns one about it.
    let corner = [
        ("sketch.line", json!({"points":[[0,20],[0,0],[20,0]],"infer":false})),
        ("sketch.constraint.fix", json!({"entity":"l1.end"})),
        ("sketch.constraint.horizontal_vertical", json!({"line":"l2","mode":"horizontal"})),
    ];
    let half = std::f64::consts::FRAC_1_SQRT_2 * 8.0;
    type Check = fn(&K) -> bool;
    let cases: [(&[(&str, serde_json::Value)], [f64; 2], Vec<[f64; 2]>, &str, Check); 5] = [
        (&line, [10., 0.], vec![[10., 0.]], "25", |k| matches!(k, K::Length { value, .. } if (value - 25.).abs() < 1e-6)),
        (&circle, [10., 0.], vec![[15., 0.]], "12", |k| matches!(k, K::Diameter { value, .. } if (value - 12.).abs() < 1e-6)),
        (&arc, [10., 0.], vec![[10. + half, half]], "6", |k| matches!(k, K::Radius { value, .. } if (value - 6.).abs() < 1e-6)),
        (&line, [10., 0.], vec![[0., 0.], [20., 0.]], "25", |k| k.value().is_some_and(|v| (v - 25.).abs() < 1e-6)),
        (&corner, [8., 8.], vec![[12., 0.], [0., 12.]], "60", |k| k.is_angle() && k.value().is_some_and(|v| (v.to_degrees() - 60.).abs() < 1e-6)),
    ];
    for (setup, centre, picks, typed, check) in cases {
        let mut h = sketch_with(setup, centre);
        let original = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let dims = dimension_count(&h);
        for p in &picks {
            h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
        }
        assert_live(&h);
        assert_eq!(h.app.session.doc.to_json(), original, "nothing changes until Enter");
        // The text follows the pointer while typing: Enter places it there.
        // (For the angle, inside the wedge both before and after it changes.)
        let cursor = if check(&solidcraft_engine::sketch::ConstraintKind::Angle { a: 0, b: 1, value: 60f64.to_radians(), flip: false }) {
            [10.4, 6.0]
        } else {
            [centre[0] + 3.0, centre[1] + 9.0]
        };
        h.step(&json!({"move":{"world":[cursor[0],cursor[1],0]}})).unwrap();
        keys(&mut h, typed);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!crate::dim_view::editing(), "{picks:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "{picks:?}");
        let new = added(&h, dims);
        assert_eq!(new.len(), 1, "{picks:?}: {new:?}");
        assert!(check(&new[0].kind), "{picks:?}: {:?}", new[0].kind);
        h.settle();
        let shown = crate::dim_view::text_at(&new[0].id).expect("the new dimension is drawn");
        let [x, y] = h.at(&json!({"world":[cursor[0],cursor[1],0]})).unwrap();
        assert!(shown.distance(egui::pos2(x as f32, y as f32)) < 40.0, "{picks:?}: text at {shown:?}, cursor at {x},{y}");
        assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.picks.len())), Some(("sketch.dimension", 0)), "ready for the next dimension");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), original);
    }
    crate::dim_view::cancel();
}

#[test]
fn type_first_without_moving_uses_the_default_place_and_expressions_work() {
    let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false}))], [10., 0.]);
    h.app.run("parameters.add", json!({"name":"width","expression":"15 mm"})).unwrap();
    h.settle();
    let dims = dimension_count(&h);
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    assert_live(&h);
    keys(&mut h, "2*width");
    h.step(&json!({"key":"Enter"})).unwrap();
    let new = added(&h, dims);
    assert_eq!(new.len(), 1);
    assert!(new[0].text.is_none(), "an unmoved pointer leaves the text in its default place: {:?}", new[0].text);
    assert!((new[0].kind.value().unwrap() - 30.).abs() < 1e-6);
    assert_eq!(h.app.session.doc.param(new[0].param.as_deref().unwrap()).unwrap().expr, "2*width");
    crate::dim_view::cancel();
}

/// Letters typed into the value are not tool shortcuts (L Line, D Dimension, C Circle…).
#[test]
fn type_first_parameter_names_are_not_taken_by_shortcuts() {
    for name in ["length", "depth", "clearance", "rim"] {
        let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false}))], [10., 0.]);
        h.app.run("parameters.add", json!({"name":name,"expression":"22 mm"})).unwrap();
        h.settle();
        let dims = dimension_count(&h);
        h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
        assert_live(&h);
        keys(&mut h, name);
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.dimension"), "{name}: a letter started another tool");
        assert!(h.app.dialog.is_none(), "{name}");
        h.step(&json!({"key":"Enter"})).unwrap();
        let new = added(&h, dims);
        assert_eq!(new.len(), 1, "{name}");
        assert!((new[0].kind.value().unwrap() - 22.).abs() < 1e-6, "{name}");
        assert_eq!(h.app.session.doc.param(new[0].param.as_deref().unwrap()).unwrap().expr, name);
        crate::dim_view::cancel();
    }
}

#[test]
fn type_first_escape_cancels_with_no_change() {
    let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false}))], [10., 0.]);
    let original = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    for typed in ["", "25"] {
        h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
        assert_live(&h);
        keys(&mut h, typed);
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(!crate::dim_view::editing());
        assert_eq!(h.app.session.doc.to_json(), original);
        assert_eq!(h.app.session.undo.len(), undo);
        assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.picks.len())), Some(("sketch.dimension", 0)), "Esc drops the picks too");
    }
    crate::dim_view::cancel();
}

/// The open sketch's lines as the next frame paints them (the viewport's sketch scene, rebuilt
/// only when its key changes, before the frame's dimensions are drawn; the harness has no GPU,
/// so the test does it): their bounds, [min x, min y, max x, max y].
fn drawn_extent(h: &mut Harness) -> [f32; 4] {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let proj = crate::viewport::projection(&h.app, rect);
    crate::viewport::refresh_sketch_scene(&mut h.app, &proj);
    let slot = h.app.viewport.sketch_slot.lock().unwrap();
    let scene = slot.as_ref().expect("a sketch scene");
    let ends = scene.overlay.as_chunks::<32>().0.iter().flat_map(|l| [&l[0..12], &l[12..24]]);
    ends.map(|b| [0, 4].map(|i| b.get(i..i + 4).and_then(|x| x.try_into().ok()).map(f32::from_le_bytes)))
        .filter_map(|[x, y]| Some([x?, y?]))
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |m, [x, y]| [m[0].min(x), m[1].min(y), m[2].max(x), m[3].max(y)])
}

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.6)
}

fn bounds(sk: &solidcraft_engine::sketch::Sketch) -> [f32; 4] {
    let (lo, hi) = sk.bounds().unwrap_or_default();
    [lo.x, lo.y, hi.x, hi.y].map(|v| v as f32)
}

/// While a value is typed the sketch is drawn as the value leaves it, not only the dimension
/// (#11584), whatever the shape; Esc draws it as it is again.
#[test]
fn typing_a_value_draws_the_sketch_at_that_value_and_escape_restores_it() {
    let fix = |entity: &str| ("sketch.constraint.fix", json!({"entity": entity}));
    let rectangle = vec![("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}))];
    let circle = vec![("sketch.circle.center", json!({"center":[10,0],"radius":5})), fix("c1.center")];
    let slot = vec![("sketch.slot.center_to_center", json!({"p0":[-20,0],"p1":[20,0],"width":20}))];
    let arc = vec![("sketch.arc.center_point", json!({"center":[10,0],"start":[18,0],"sweep":90})), fix("a1.center")];
    let spline = vec![
        ("sketch.spline.fit_point", json!({"points": [[-30, 0], [-10, 18], [10, 6], [30, 20]]})),
        ("sketch.line", json!({"points":[[30,20],[30,-10]],"infer":true})),
    ];
    let mixed = vec![
        ("sketch.circle.center", json!({"center":[0,0],"radius":10})),
        ("sketch.circle.center", json!({"center":[40,0],"radius":10})),
        ("sketch.line", json!({"points":[[0,10],[40,10]],"infer":false})),
        ("sketch.constraint.tangent", json!({"a":"l1","b":"c1"})),
        ("sketch.constraint.tangent", json!({"a":"l1","b":"c2"})),
        ("sketch.constraint.equal", json!({"a":"c1","b":"c2"})),
        fix("c1.center"),
        fix("c2.center"),
    ];
    let half = std::f64::consts::FRAC_1_SQRT_2 * 8.0;
    let cases: [(&str, &[(&str, serde_json::Value)], [f64; 2], Vec<[f64; 2]>, &str); 6] = [
        ("rectangle side", &rectangle, [20., 10.], vec![[20., 0.]], "60"),
        ("circle diameter", &circle, [10., 0.], vec![[15., 0.]], "20"),
        ("slot side", &slot, [0., 0.], vec![[0., 10.]], "60"),
        ("arc radius", &arc, [10., 0.], vec![[10. + half, half]], "12"),
        ("spline end", &spline, [0., 5.], vec![[30., 5.]], "50"),
        ("tangent equal circles", &mixed, [20., 0.], vec![[-10., 0.]], "30"),
    ];
    for (name, setup, centre, picks, typed) in cases {
        let mut h = sketch_with(setup, centre);
        // Far enough out that the grown shapes stay in view (the drawn lines stop at its edge).
        h.app.cam.distance = 200.0;
        h.settle();
        let real = bounds(&solved(&h));
        let before = drawn_extent(&mut h);
        assert!(near(before, real), "{name}: drawn {before:?}, sketch {real:?}");
        for p in &picks {
            h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
        }
        assert_live(&h);
        keys(&mut h, typed);
        // What the frame after the last key paints, against the typed value's solve a frame later.
        let shown = drawn_extent(&mut h);
        h.frames(1);
        let (_, _, preview) = crate::dim_view::draft_preview().expect("the draft is open");
        let target = bounds(&preview);
        assert!(!near(target, real), "{name}: the typed value changes the sketch: {target:?}");
        assert!(near(shown, target), "{name}: the sketch follows the typed value: drawn {shown:?}, solved {target:?}");
        assert!(near(bounds(&solved(&h)), real), "{name}: nothing changes until Enter");
        // A value that does not solve (here half typed) keeps the last one that did.
        keys(&mut h, "*");
        assert_eq!(crate::dim_view::draft_preview().map(|(expr, _, _)| expr), Some(format!("{typed}*")));
        let kept = drawn_extent(&mut h);
        assert!(near(kept, target), "{name}: an unsolved value keeps the last drawn: {kept:?}");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(!crate::dim_view::editing());
        let after = drawn_extent(&mut h);
        assert!(near(after, real), "{name}: Esc draws the sketch as it is: {after:?}");
        crate::dim_view::cancel();
    }
}

/// Each solve of a typed value redraws the sketch, also two between frames (a moved text and a
/// typed value in one frame), and a solve back to an earlier value: the scene is keyed on the
/// solve, not on where its result happens to be in memory.
#[test]
fn every_solve_of_a_typed_value_redraws_the_sketch() {
    let mut h = sketch_with(&[("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}))], [20., 10.]);
    h.app.cam.distance = 300.0;
    h.settle();
    h.step(&json!({"click":{"world":[20,0,0]}})).unwrap();
    assert_live(&h);
    keys(&mut h, "60");
    let sixty = drawn_extent(&mut h);
    let mut solves = std::collections::BTreeSet::new();
    for _ in 0..4 {
        crate::dim_view::resolve(&h.app, "70");
        crate::dim_view::resolve(&h.app, "80");
        assert!(solves.insert(crate::dim_view::preview_solve(&h.app).expect("a preview")), "a new solve has a new number");
        let (_, _, preview) = crate::dim_view::draft_preview().expect("the draft is open");
        let drawn = drawn_extent(&mut h);
        assert!(!near(drawn, sixty) && near(drawn, bounds(&preview)), "drawn {drawn:?}, solved {:?}", bounds(&preview));
        crate::dim_view::resolve(&h.app, "60");
        assert!(near(drawn_extent(&mut h), sixty));
    }
    crate::dim_view::cancel();
}

/// While a value is typed the sketch is drawn at it, so a profile under the pointer is not lit
/// where the design has it (over the resized one); it is again once the value is let go.
#[test]
fn a_typed_value_does_not_light_the_design_s_profile_under_the_pointer() {
    let mut h = sketch_with(&[("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}))], [20., 10.]);
    h.step(&json!({"click":{"world":[20,0,0]}})).unwrap();
    assert_live(&h);
    keys(&mut h, "60");
    let sketch = h.app.session.active_sketch.unwrap();
    h.app.viewport.hover = Some(crate::viewport::Hit::Profile { sketch, index: 0 });
    let key = crate::viewport::highlight_key(&h.app);
    assert!(crate::viewport::build_highlight(&h.app).merged().trans.is_empty(), "no profile lit while the value is typed");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.app.viewport.hover = Some(crate::viewport::Hit::Profile { sketch, index: 0 });
    assert_ne!(crate::viewport::highlight_key(&h.app), key, "letting the value go lights it again");
    assert!(!crate::viewport::build_highlight(&h.app).merged().trans.is_empty(), "lit as before");
    crate::dim_view::cancel();
}

/// Until a value is typed the sketch is drawn as the design has it, so a picked dimension's
/// value box alone does not put the view in the typed preview: the profile under the pointer
/// stays lit. The first key does.
#[test]
fn a_dimension_only_picked_keeps_the_design_view_until_a_value_is_typed() {
    let mut h = sketch_with(&[("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}))], [20., 10.]);
    h.step(&json!({"click":{"world":[20,0,0]}})).unwrap();
    assert_live(&h);
    assert!(crate::dim_view::preview_solve(&h.app).is_none(), "nothing typed yet: no preview");
    let sketch = h.app.session.active_sketch.unwrap();
    h.app.viewport.hover = Some(crate::viewport::Hit::Profile { sketch, index: 0 });
    assert!(!crate::viewport::build_highlight(&h.app).merged().trans.is_empty(), "the profile is lit while only picked");
    keys(&mut h, "6");
    assert!(crate::dim_view::preview_solve(&h.app).is_some(), "a key starts the preview");
    crate::dim_view::cancel();
}

/// A selected profile is not lit where the design has it while a value is typed either.
#[test]
fn a_typed_value_does_not_light_a_selected_design_profile() {
    let mut h = sketch_with(&[("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}))], [20., 10.]);
    h.step(&json!({"click":{"world":[20,0,0]}})).unwrap();
    assert_live(&h);
    keys(&mut h, "60");
    let sketch = h.app.session.active_sketch.unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    assert!(crate::dim_view::preview_solve(&h.app).is_some(), "the value is still typed");
    assert!(crate::viewport::build_highlight(&h.app).merged().trans.is_empty(), "no profile lit while the value is typed");
    crate::dim_view::cancel();
    assert!(!crate::viewport::build_highlight(&h.app).merged().trans.is_empty(), "lit once the value is let go");
}

/// While a value is typed the sketch's curves are sampled before its profiles: a sketch whose
/// profiles would use up the sampling budget still has its curves drawn (its fills go first).
#[test]
fn a_typed_value_draws_the_curves_before_the_profiles_use_up_the_budget() {
    let mut h = sketch_with(
        &[("sketch.circle.center", json!({"center":[10,0],"radius":5})), ("sketch.constraint.fix", json!({"entity": "c1.center"}))],
        [10., 0.],
    );
    h.step(&json!({"click":{"world":[15,0,0]}})).unwrap();
    assert_live(&h);
    keys(&mut h, "20");
    let (_, _, preview) = crate::dim_view::draft_preview().expect("the draft is open");
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let proj = crate::viewport::projection(&h.app, rect);
    let plane = h.app.session.world_state().unwrap().sketch(h.app.session.active_sketch.unwrap()).unwrap().plane;
    let mut all = solidcraft_engine::render::SamplingBudget::new(131_072, 1_048_576);
    let need = crate::sketch_display::curve_with_budget(&preview, 0, &plane, &proj, h.app.viewport.pixels_per_point(), &mut all).vertex_count;
    assert!(need > 4, "the circle takes some vertices: {need}");
    crate::sketch_display::UNCACHED_VERTICES.with(|v| v.set(Some(need)));
    let drawn = drawn_extent(&mut h);
    crate::sketch_display::UNCACHED_VERTICES.with(|v| v.set(None));
    assert!(near(drawn, bounds(&preview)), "the circle is drawn at the typed value: drawn {drawn:?}, solved {:?}", bounds(&preview));
    crate::dim_view::cancel();
}

/// Is a sketch point drawn at `world` this frame (its filled square)?
fn point_drawn(h: &mut Harness, world: [f64; 2]) -> bool {
    let [x, y] = h.at(&json!({"world":[world[0], world[1], 0]})).unwrap();
    let at = egui::pos2(x as f32, y as f32);
    h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.width() == 5.0 && r.rect.center().distance(at) < 0.5))
}

/// Is a sketch curve's hover highlight painted this frame?
fn hover_painted(h: &Harness) -> bool {
    let col = egui::epaint::ColorMode::Solid(solidcraft_theme::Tokens::get().hover_profile_edge);
    h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Path(p) if p.stroke.width == 3.0 && p.stroke.color == col))
}

/// While a value is typed, the sketch's points and constraint glyphs are drawn where the value
/// puts them as well as its curves, the next frame already (the value is solved when typed), and
/// no hover highlight traces a curve of the design; Esc puts everything back.
#[test]
fn typing_a_value_draws_points_and_glyphs_there_and_no_hover_of_the_design() {
    let rectangle = [("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}))];
    let mut h = sketch_with(&rectangle, [30., 15.]);
    h.app.cam.distance = 200.0;
    h.settle();
    let glyphs = crate::sketch_tools::glyph_positions();
    assert!(!glyphs.is_empty());
    assert!(point_drawn(&mut h, [40., 20.]));
    h.step(&json!({"click":{"world":[20,0,0]}})).unwrap();
    assert_live(&h);
    keys(&mut h, "60");
    // The frame after the last key, as the app draws it.
    h.frames(1);
    assert!(point_drawn(&mut h, [60., 30.]), "the corner is drawn where 60 puts it");
    assert!(!point_drawn(&mut h, [40., 20.]), "no point where the design has it");
    // The right side's glyph moves with its middle, from (40, 10) to (60, 15).
    let [x0, y0] = h.at(&json!({"world":[40,10,0]})).unwrap();
    let [x1, y1] = h.at(&json!({"world":[60,15,0]})).unwrap();
    let shift = egui::vec2((x1 - x0) as f32, (y1 - y0) as f32);
    let typed = crate::sketch_tools::glyph_positions();
    let moved = |id: &String, at: egui::Pos2| glyphs.iter().any(|(was_id, was)| was_id == id && (at - *was - shift).length() < 1.5);
    assert!(typed.iter().any(|(id, at)| moved(id, *at)), "a glyph follows the right side: {glyphs:?} -> {typed:?}, shift {shift:?}");
    // Over where the design's right side is, nothing is drawn, so nothing lights up.
    h.step(&json!({"move":{"world":[40,10,0]}})).unwrap();
    h.frames(1);
    assert!(!hover_painted(&h), "no hover highlight of the design's curve");
    // One more key and one frame: the value is solved in the frame it is typed, so the next
    // frame's sketch scene, built before the dimensions are drawn, is already at that value.
    h.frame_with(vec![egui::Event::Text("5".into())]);
    let (text, solved) = crate::dim_view::solved_for().expect("the draft is open");
    assert_eq!((text.as_str(), solved.as_str()), ("605", "605"));
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(1);
    assert!(point_drawn(&mut h, [40., 20.]));
    assert_eq!(crate::sketch_tools::glyph_positions(), glyphs);
    crate::dim_view::cancel();
}

/// Place first still works: a click before typing puts the text there and keeps the value
/// (selected, so typing replaces it); Tab leaves the picks for a click to place, as before.
#[test]
fn type_first_keeps_the_place_first_flow() {
    let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false}))], [10., 0.]);
    let dims = dimension_count(&h);
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    assert_live(&h);
    h.step(&json!({"click":{"world":[10,-7,0]}})).unwrap();
    assert!(crate::dim_view::editing());
    assert_eq!(crate::dim_view::live(), None, "the text is pinned");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")));
    h.step(&json!({"move":{"world":[0,12,0]}})).unwrap();
    keys(&mut h, "18");
    h.step(&json!({"key":"Enter"})).unwrap();
    let new = added(&h, dims);
    assert_eq!(new.len(), 1);
    assert!((new[0].kind.value().unwrap() - 18.).abs() < 1e-6);
    h.settle();
    let shown = crate::dim_view::text_at(&new[0].id).unwrap();
    let [x, y] = h.at(&json!({"world":[10,-7,0]})).unwrap();
    assert!(shown.distance(egui::pos2(x as f32, y as f32)) < 40.0, "the pinned place wins over the pointer: {shown:?} vs {x},{y}");
    // Tab before typing hands the picks back to the place-first flow.
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    assert_live(&h);
    h.frames(4);
    h.step(&json!({"key":"Tab"})).unwrap();
    h.settle();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.len()), Some(1));
    h.step(&json!({"click":{"world":[10,6,0]}})).unwrap();
    assert!(crate::dim_view::editing());
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")));
    keys(&mut h, "21");
    h.step(&json!({"key":"Enter"})).unwrap();
    let new = added(&h, dims);
    assert!((new[0].kind.value().unwrap() - 21.).abs() < 1e-6);
    crate::dim_view::cancel();
}

/// Put the value field's caret at `at` with nothing selected, as the field itself does when it
/// misses the keyboard for a frame (a WebView2 showed the caret before the value, #11204).
fn caret_without_the_person(h: &Harness, at: usize) {
    let id = egui::Id::unique("sc_dim_edit");
    let mut state = egui::TextEdit::load_state(&h.ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
    state.store(&h.ctx, id);
}

/// A primary click at sketch point `at`, the button held down for `frames` frames.
fn held_click(h: &mut Harness, at: [f64; 2], frames: usize) {
    h.step(&json!({"move":{"world":[at[0],at[1],0]}})).unwrap();
    let [x, y] = h.at(&json!({"world":[at[0],at[1],0]})).unwrap();
    let pos = egui::pos2(x as f32, y as f32);
    let (button, modifiers) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
    h.app.synthetic.push(egui::Event::PointerButton { pos, button, pressed: true, modifiers });
    h.frames(frames);
    h.app.synthetic.push(egui::Event::PointerButton { pos, button, pressed: false, modifiers });
    h.settle();
}

/// The value field's caret and selection end (characters).
fn caret(h: &Harness) -> Option<(usize, usize)> {
    egui::TextEdit::load_state(&h.ctx, egui::Id::unique("sc_dim_edit"))
        .and_then(|s| s.cursor.char_range())
        .map(|r| (r.primary.index.0, r.secondary.index.0))
}

/// Until the person takes the proposed value over, the first digit they type replaces all of
/// it (#11204): however long the click that placed it was held, frames later, and whatever moved
/// the caret without them. Typed without Ctrl+A, as a person does.
#[test]
fn typed_digits_replace_the_proposed_value_whatever_moved_the_caret() {
    for held in [1usize, 4, 12] {
        let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false}))], [10., 0.]);
        let dims = dimension_count(&h);
        h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
        assert_live(&h);
        // A click held `held` frames: what a person's 60 to 150 ms click is at 60 Hz and beyond.
        held_click(&mut h, [10., -7.], held);
        assert_eq!(crate::dim_view::live(), None, "held {held}: the text is pinned");
        h.frames(12);
        caret_without_the_person(&h, 0);
        h.frames(2);
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")), "held {held}");
        keys(&mut h, "400");
        assert_eq!(crate::dim_view::draft_preview().map(|d| d.0).as_deref(), Some("400"), "held {held}");
        h.step(&json!({"key":"Enter"})).unwrap();
        let new = added(&h, dims);
        assert_eq!(new.len(), 1, "held {held}");
        assert!((new[0].kind.value().unwrap() - 400.).abs() < 1e-6, "held {held}: {:?}", new[0].kind);
        crate::dim_view::cancel();
    }
}

/// A caret the person put somewhere stays there: Home then 1 writes in front of the value, and a
/// click into the field types where it landed (#11204).
#[test]
fn a_caret_the_person_moved_stays_where_they_put_it() {
    let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false}))], [10., 0.]);
    let dims = dimension_count(&h);
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    assert_live(&h);
    h.step(&json!({"click":{"world":[10,-7,0]}})).unwrap();
    h.frames(4);
    h.step(&json!({"key":"Home"})).unwrap();
    h.frames(4);
    assert_eq!(caret(&h), Some((0, 0)), "Home put the caret before the value");
    keys(&mut h, "1");
    h.frames(4);
    assert_eq!(caret(&h), Some((1, 1)), "the caret stays after what was typed");
    assert_eq!(crate::dim_view::draft_preview().map(|d| d.0).as_deref(), Some("120 mm"));
    h.step(&json!({"key":"Enter"})).unwrap();
    let new = added(&h, dims);
    assert_eq!(new.len(), 1);
    assert!((new[0].kind.value().unwrap() - 120.).abs() < 1e-6, "{:?}", new[0].kind);
    crate::dim_view::cancel();

    // A click into the field puts the caret where it landed: typing goes there.
    let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false}))], [10., 0.]);
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    h.step(&json!({"click":{"world":[10,-7,0]}})).unwrap();
    h.frames(4);
    let [x, y] = h.widget("20 mm").expect("the value field");
    h.step(&json!({"click":[x, y]})).unwrap();
    h.frames(4);
    assert!(crate::dim_view::editing(), "a click into the field keeps the value open");
    let placed = caret(&h);
    assert!(placed.is_some_and(|(a, b)| a == b), "the click placed a caret: {placed:?}");
    keys(&mut h, "4");
    let expr = crate::dim_view::draft_preview().map(|d| d.0).unwrap_or_default();
    assert!(expr.len() == "20 mm4".len() && expr.contains('4') && expr != "4", "typing went in at the click, not over the value: {expr:?}");
    crate::dim_view::cancel();
}

/// Type-first, the text follows the pointer: moving it from across the picks (the distance
/// between them) to above or beside them switches to the horizontal or vertical distance and
/// back. Until something is typed the value follows the dimension, so the preview measures the
/// picked points where they are (it neither moves nor scales them) and Enter keeps them there.
#[test]
fn type_first_switching_between_aligned_horizontal_and_vertical_keeps_the_picked_points() {
    use solidcraft_engine::sketch::ConstraintKind as K;
    let end = [12., 16.];
    let mid = [6., 8.];
    // Across from the picks, above them, beside them.
    let (across, above, beside) = ([-5., 12.], [6., 25.], [-10., 1.]);
    type Kind = fn(&K) -> bool;
    let aligned: Kind = |k| matches!(k, K::Distance { .. } | K::Length { .. });
    let horizontal: Kind = |k| matches!(k, K::DistanceX { .. });
    let vertical: Kind = |k| matches!(k, K::DistanceY { .. });
    let picks: [Vec<[f64; 2]>; 2] = [vec![[0., 0.], end], vec![mid]];
    for picks in picks {
        for (commit_at, commit_kind, commit_value) in [(above, horizontal, 12.), (beside, vertical, 16.), (across, aligned, 20.)] {
            let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],end],"infer":false}))], mid);
            let undo = h.app.session.undo.len();
            for p in &picks {
                h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
            }
            assert_live(&h);
            for (at, kind, value) in [
                (across, aligned, 20.),
                (above, horizontal, 12.),
                (across, aligned, 20.),
                (beside, vertical, 16.),
                (commit_at, commit_kind, commit_value),
            ] {
                h.step(&json!({"move":{"world":[at[0],at[1],0]}})).unwrap();
                h.settle();
                let (expr, c, sk) = crate::dim_view::draft_preview().expect("the draft is open");
                let ctx = format!("{picks:?} at {at:?}: {expr} {:?}", c.kind);
                assert!(kind(&c.kind), "{ctx}");
                assert!((c.kind.value().unwrap() - value).abs() < 1e-6, "{ctx}");
                assert_eq!(expr, format!("{value} mm"), "{ctx}");
                let a = sk.point(sk.resolve_point("l1.start").unwrap()).unwrap();
                let b = sk.point(sk.resolve_point("l1.end").unwrap()).unwrap();
                assert!(
                    a.dist(cad_values::Vec2::new(0., 0.)) < 1e-6 && b.dist(cad_values::Vec2::new(end[0], end[1])) < 1e-6,
                    "{ctx}: the preview moved the points to {a:?} {b:?}"
                );
            }
            h.step(&json!({"key":"Enter"})).unwrap();
            assert!(!crate::dim_view::editing());
            assert_eq!(h.app.session.undo.len(), undo + 1);
            let sk = solved(&h);
            let a = sk.point(sk.resolve_point("l1.start").unwrap()).unwrap();
            let b = sk.point(sk.resolve_point("l1.end").unwrap()).unwrap();
            assert!(
                a.dist(cad_values::Vec2::new(0., 0.)) < 1e-6 && b.dist(cad_values::Vec2::new(end[0], end[1])) < 1e-6,
                "{picks:?} at {commit_at:?}: {a:?} {b:?}"
            );
            let new = added(&h, 0);
            assert_eq!(new.len(), 1);
            assert!(commit_kind(&new[0].kind), "{picks:?} at {commit_at:?}: {:?}", new[0].kind);
            assert!((new[0].kind.value().unwrap() - commit_value).abs() < 1e-6, "{:?}", new[0].kind);
            // The committed dimension's text is where the pointer left it, and its extension lines
            // start at the picked points.
            h.settle();
            let shown = crate::dim_view::text_at(&new[0].id).expect("the new dimension is drawn");
            let [x, y] = h.at(&json!({"world":[commit_at[0],commit_at[1],0]})).unwrap();
            assert!(shown.distance(egui::pos2(x as f32, y as f32)) < 40.0, "{picks:?}: text at {shown:?}, cursor at {x},{y}");
            crate::dim_view::cancel();
        }
    }
}

#[test]
fn midpoint_then_edge_creates_a_distance_in_one_undo_step() {
    use solidcraft_engine::sketch::ConstraintKind;
    let mut h = line([20., 0.]);
    h.app.run("sketch.line", json!({"points":[[-10,-10],[-10,20]]})).unwrap();
    h.app.run("sketch.constraint.fix", json!({"entity":"l2"})).unwrap();
    h.settle();
    let baseline = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    for accept in [false, true] {
        place(&mut h, &[[10., 0.], [-10., -5.]], [0., -8.]);
        let (_, c, sk) = crate::dim_view::draft_preview().unwrap();
        let ConstraintKind::PointLineDistance { p, l, .. } = c.kind else { panic!("MID to edge must be a distance: {:?}", c.kind) };
        assert_eq!(sk.curves[l].id, "l2");
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { p: q, l: 0 } if q == p)));
        assert_eq!(h.app.session.doc.to_json(), baseline, "preview creates no persistent helper");
        if !accept {
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(h.app.tool.as_ref().unwrap().point_picks.is_empty());
            continue;
        }
        type_value(&mut h, "25 mm");
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!crate::dim_view::editing());
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let state = crate::open_meshing::session_world(&h.app.session);
        let solved = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert!(solved.report.ok());
        let sk = &solved.sketch;
        let c = sk.constraints.iter().find(|c| c.param.is_some()).unwrap();
        assert!(matches!(c.kind, ConstraintKind::PointLineDistance { .. }));
        assert!((solidcraft_engine::sketch::measure_dimension(sk, &c.kind).unwrap() - 25.).abs() < 1e-6);
        let accepted = h.app.session.doc.to_json();
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), baseline);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), accepted);
    }
    crate::dim_view::cancel();
}

/// The short sketch edge overlaps a face's automatically projected boundary.
fn midpoint_face_sketch() -> Harness {
    use cad_values::Vec3;
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-10,-5],"p1":[10,15]})).unwrap();
    h.app.finish_sketch();
    h.app.run("solid.extrude", json!({"distance":10})).unwrap();
    h.app.run("sketch.create", json!({"plane":{"face":[0,5,10]}})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let ss = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let plane = ss.plane;
    assert!(ss.sketch.curves.iter().any(|c| c.link.is_some()));
    for ends in [[[-8., -5.], [2., -5.]], [[3., 2.], [7., 6.]]] {
        let points: Vec<_> = ends
            .into_iter()
            .map(|p| {
                let q = plane.to_local(Vec3::new(p[0], p[1], 10.));
                [q.x, q.y]
            })
            .collect();
        h.app.run("sketch.line", json!({"points":points,"infer":false})).unwrap();
    }
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 90.;
    h.app.cam.target = Vec3::new(0., 5., 10.);
    h.settle();
    h
}

#[test]
fn overlapping_sketch_midpoint_to_model_edge_dimensions_the_snapped_point() {
    use solidcraft_engine::sketch::{ConstraintKind, Shape};
    let mut h = midpoint_face_sketch();
    let baseline = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    for p in [[-3., -5.], [10., 2.], [4., -10.]] {
        h.step(&json!({"click":{"world":[p[0],p[1],10.]}})).unwrap();
    }
    let (_, c, sk) = crate::dim_view::draft_preview().expect("MID to projected model edge has a draft");
    let ConstraintKind::PointLineDistance { p, l, .. } = c.kind else { panic!("expected point/edge distance: {:?}", c.kind) };
    assert!(sk.curves[l].link.is_some());
    let source = sk
        .constraints
        .iter()
        .find_map(|c| match c.kind {
            ConstraintKind::Midpoint { p: q, l } if p == q => Some(l),
            _ => None,
        })
        .unwrap();
    assert!(sk.curves[source].link.is_none(), "the short sketch edge won the overlapping pick");
    let Shape::Line { a, b } = sk.shape(source).unwrap() else { panic!() };
    assert!((a.dist(b) - 10.).abs() < 1e-6);
    assert!((solidcraft_engine::sketch::measure_dimension(&sk, &c.kind).unwrap() - 13.).abs() < 1e-6);
    assert_eq!(h.app.session.doc.to_json(), baseline);
    type_value(&mut h, "12 mm");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), baseline);
    crate::dim_view::cancel();
}

#[test]
fn midpoint_pairs_dimension_sketch_and_projected_model_edges() {
    use solidcraft_engine::sketch::ConstraintKind;
    for (first, second, projected) in [
        ([-3_f64, -5.], [5., 4.], [false, false]),
        ([-3., -5.], [10., 5.], [false, true]),
        ([10., 5.], [-3., -5.], [true, false]),
        ([0., -5.], [10., 5.], [true, true]),
    ] {
        let mut h = midpoint_face_sketch();
        let baseline = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        for p in [first, second] {
            h.step(&json!({"click":{"world":[p[0],p[1],10.]}})).unwrap();
        }
        let at = [(first[0] + second[0]) * 0.5, (first[1] + second[1]) * 0.5];
        assert_eq!(h.app.session.doc.to_json(), baseline);
        h.step(&json!({"click":{"world":[at[0],at[1],10.]}})).unwrap();
        if crate::dim_view::editing() {
            h.step(&json!({"key":"Enter"})).unwrap();
        }
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let c = sk.constraints.iter().rev().find(|c| c.kind.is_dimension()).expect("two MID picks commit a distance");
        let ConstraintKind::Distance { p, q, .. } = c.kind else { panic!("expected midpoint distance for {projected:?}: {:?}", c.kind) };
        for (point, expected) in [(p, projected[0]), (q, projected[1])] {
            let l = sk
                .constraints
                .iter()
                .find_map(|c| match c.kind {
                    ConstraintKind::Midpoint { p, l } if p == point => Some(l),
                    _ => None,
                })
                .expect("each pick remains a midpoint");
            assert_eq!(sk.curves[l].link.is_some(), expected);
        }
        let measured = ((first[0] - second[0]).det_powi(2) + (first[1] - second[1]).det_powi(2)).sqrt();
        assert!((solidcraft_engine::sketch::measure_dimension(sk, &c.kind).unwrap() - measured).abs() < 1e-6);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), baseline);
        crate::dim_view::cancel();
    }
}

#[test]
fn midpoint_selection_keeps_line_circle_gap_dimensions_in_both_orders() {
    use solidcraft_engine::sketch::ConstraintKind;
    for reverse in [false, true] {
        let mut h = line([20., 0.]);
        h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":3})).unwrap();
        h.settle();
        let baseline = h.app.session.doc.to_json();
        let picks = if reverse { [[13., 10.], [10., 0.]] } else { [[10., 0.], [13., 10.]] };
        place(&mut h, &picks, [25., 5.]);
        let (_, c, sk) = crate::dim_view::draft_preview().expect("the edge-to-edge gap remains available");
        assert!(matches!(c.kind, ConstraintKind::LineCircleDistance { value, .. } if (value - 7.).abs() < 1e-6));
        assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), baseline);
        crate::dim_view::cancel();
    }
}

#[test]
fn midpoint_dimension_orientation_follows_the_pointer_before_placement() {
    use solidcraft_engine::sketch::ConstraintKind;
    for (first, second) in [([-3_f64, -5.], [5., 4.]), ([-3., -5.], [10., 5.]), ([10., 5.], [-3., -5.]), ([0., -5.], [10., 5.])] {
        for (horizontal, held_y, reused) in
            [(true, false, false), (false, false, false), (true, true, false), (false, true, false), (true, false, true), (false, false, true)]
        {
            if held_y && (first != [-3., -5.] || second != [10., 5.]) {
                continue;
            }
            let mut h = midpoint_face_sketch();
            if held_y {
                let state = crate::open_meshing::session_world(&h.app.session);
                let ss = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
                let short = ss.sketch.curves.iter().find(|c| c.link.is_none()).unwrap().id.clone();
                let bottom = ss
                    .sketch
                    .curves
                    .iter()
                    .enumerate()
                    .find_map(|(i, c)| {
                        c.link.as_ref()?;
                        let solidcraft_engine::sketch::Shape::Line { a, b } = ss.sketch.shape(i)? else {
                            return None;
                        };
                        ((ss.plane.to_world(a).y + 5.).abs() < 1e-6 && (ss.plane.to_world(b).y + 5.).abs() < 1e-6).then(|| c.id.clone())
                    })
                    .unwrap();
                for end in ["start", "end"] {
                    h.app.run("sketch.constraint.coincident", json!({"a":format!("{short}.{end}"),"b":bottom})).unwrap();
                }
                h.settle();
            }
            if reused {
                let state = crate::open_meshing::session_world(&h.app.session);
                let ss = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
                let mid_ref = |point: [f64; 2]| {
                    ss.sketch
                        .curves
                        .iter()
                        .enumerate()
                        .find_map(|(i, c)| {
                            let solidcraft_engine::sketch::Shape::Line { a, b } = ss.sketch.shape(i)? else {
                                return None;
                            };
                            let at = ss.plane.to_world((a + b) * 0.5);
                            ((at.x - point[0]).abs() < 1e-6 && (at.y - point[1]).abs() < 1e-6).then(|| format!("mid:{}", c.id))
                        })
                        .unwrap()
                };
                h.app.run("sketch.dimension", json!({"entities":[mid_ref(first),mid_ref(second)],"driven":true})).unwrap();
                h.settle();
            }
            let baseline = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            h.step(&json!({"start":"sketch.dimension"})).unwrap();
            for p in [first, second] {
                h.step(&json!({"click":{"world":[p[0],p[1],10.]}})).unwrap();
            }
            assert!(!crate::dim_view::editing(), "choose the midpoint span's orientation before entering a value");
            let above = [(first[0] + second[0]) * 0.5, first[1].max(second[1]) + 3.];
            let beside = [first[0].max(second[0]) + 3., (first[1] + second[1]) * 0.5];
            // Switch back and forth without accepting or changing the picked midpoints.
            for is_x in [true, false, true, horizontal] {
                let at = if is_x { above } else { beside };
                h.step(&json!({"move":{"world":[at[0],at[1],10.]}})).unwrap();
                h.settle();
                let c = crate::dim_view::draft_preview()
                    .map(|(_, c, _)| c)
                    .or_else(|| crate::dim_view::placement_dimension_preview(&h.app))
                    .expect("a midpoint dimension previews before placement");
                assert!(
                    if is_x { matches!(c.kind, ConstraintKind::DistanceX { .. }) } else { matches!(c.kind, ConstraintKind::DistanceY { .. }) },
                    "{first:?} to {second:?}, horizontal={is_x}: {:?}",
                    c.kind
                );
                let expected = if is_x { (first[0] - second[0]).abs() } else { (first[1] - second[1]).abs() };
                assert!((c.kind.value().unwrap() - expected).abs() < 1e-6);
                assert_eq!(h.app.session.doc.to_json(), baseline);
            }
            let at = if horizontal { above } else { beside };
            h.step(&json!({"click":{"world":[at[0],at[1],10.]}})).unwrap();
            if crate::dim_view::editing() {
                h.step(&json!({"key":"Enter"})).unwrap();
            }
            let state = crate::open_meshing::session_world(&h.app.session);
            let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            let c = sk.constraints.iter().rev().find(|c| c.kind.is_dimension()).unwrap();
            assert!(if horizontal { matches!(c.kind, ConstraintKind::DistanceX { .. }) } else { matches!(c.kind, ConstraintKind::DistanceY { .. }) });
            if held_y {
                assert_eq!(c.driven, !horizontal, "the vertical span is fixed by the model edge");
            }
            assert_eq!(
                sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })).count(),
                2,
                "reuse the picked midpoint points"
            );
            assert_eq!(h.app.session.undo.len(), undo + 1);
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.to_json(), baseline);
            crate::dim_view::cancel();
        }
    }
}

/// A finished, extruded 20 x 10 rectangle whose dimensions are shown in the model view (Show
/// Dimensions): the width `d1` is driven by the user parameter `width`, the height `d2` is a
/// plain value. Returns the harness and the sketch id.
fn shown_dimensions() -> (Harness, u64) {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"width","expression":"20 mm"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"width","text_at":[10,-4]})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l2"],"value":10,"text_at":[24,5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":sketch,"distance":5,"body_name":"Plate"})).unwrap();
    crate::browser::set_sketch_visible(&mut h.app, sketch, true);
    h.app.session.visibility.shown_dimensions.push(sketch);
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 80.0;
    h.app.cam.target = cad_values::Vec3::new(10.0, 5.0, 0.0);
    h.settle();
    (h, sketch)
}

/// The painted model-view text of the dimension driven by `param`.
fn model_text_shape(h: &Harness, param: &str) -> egui::epaint::TextShape {
    let sk = h
        .app
        .session
        .world_state()
        .unwrap()
        .sketch(h.app.session.doc.features.iter().find(|f| f.name.starts_with("Sketch")).unwrap().id)
        .unwrap()
        .sketch
        .clone();
    let id = sk.constraints.iter().find(|c| c.param.as_deref() == Some(param)).unwrap().id.clone();
    let (_, _, centre) = crate::dim_view::model_drawn().into_iter().find(|(_, d, _)| *d == id).expect("the dimension is shown in the model view");
    h.shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if (t.visual_bounding_rect().center() - centre).length() < 2.0 => Some(t.clone()),
            _ => None,
        })
        .expect("the dimension's value is painted")
}

/// The painted model-view text of the shown dimension with this constraint `id` in `sketch`.
fn model_text_shape_of(h: &Harness, sketch: u64, id: &str) -> egui::epaint::TextShape {
    let (_, _, centre) =
        crate::dim_view::model_drawn().into_iter().find(|(s, d, _)| *s == sketch && d == id).expect("the dimension is shown in the model view");
    h.shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if (t.visual_bounding_rect().center() - centre).length() < 2.0 => Some(t.clone()),
            _ => None,
        })
        .expect("the dimension's value is painted")
}

/// The model view's text of the dimension driven by `param` (screen).
fn model_text(h: &Harness, param: &str) -> [f32; 2] {
    let sk = h
        .app
        .session
        .world_state()
        .unwrap()
        .sketch(h.app.session.doc.features.iter().find(|f| f.name.starts_with("Sketch")).unwrap().id)
        .unwrap()
        .sketch
        .clone();
    let id = sk.constraints.iter().find(|c| c.param.as_deref() == Some(param)).unwrap().id.clone();
    let (_, _, p) = crate::dim_view::model_drawn().into_iter().find(|(_, d, _)| *d == id).expect("the dimension is shown in the model view");
    [p.x, p.y]
}

/// The extruded plate's width and depth (x, y), rounded to 0.001 mm.
fn plate_max(h: &Harness) -> [f64; 2] {
    let b = h.app.session.world_state().unwrap().body("Plate").unwrap().mesh().bounds();
    [((b.max.x - b.min.x) * 1000.0).round() / 1000.0, ((b.max.y - b.min.y) * 1000.0).round() / 1000.0]
}

/// A shown dimension is painted with the model view, before the panels laid over the view, so
/// a panel covers it instead of the dimension's lines and value drawing over the panel (#16846).
#[test]
fn shown_dimensions_are_painted_under_the_panels() {
    fn has_text(shape: &egui::Shape, text: &str) -> bool {
        match shape {
            egui::Shape::Text(t) => t.galley.text() == text,
            egui::Shape::Vec(shapes) => shapes.iter().any(|s| has_text(s, text)),
            _ => false,
        }
    }
    let (h, _) = shown_dimensions();
    let (_, _, centre) = crate::dim_view::model_drawn().into_iter().next().expect("a dimension is shown in the model view");
    let dimension = h
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, egui::Shape::Text(t) if (t.visual_bounding_rect().center() - centre).length() < 2.0))
        .expect("the dimension's value is painted");
    let panel = h.shapes.iter().position(|s| has_text(&s.shape, "Browser")).expect("the Browser panel is painted");
    assert!(dimension < panel, "the dimension (shape {dimension}) is painted before the Browser panel (shape {panel})");
}

#[test]
fn double_clicking_a_shown_dimension_edits_it_without_editing_the_sketch() {
    let (mut h, _) = shown_dimensions();
    let camera = (h.app.cam.target, h.app.cam.distance);
    let undo = h.app.session.undo.len();
    assert!((plate_max(&h)[1] - 10.0).abs() < 1e-6);
    let at = model_text(&h, "d2");
    h.step(&json!({"click":at,"double":true})).unwrap();
    assert!(crate::dim_view::editing(), "the double-click opens the value");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")));
    assert_eq!(h.app.session.active_sketch, None, "the sketch is not edited");
    type_value(&mut h, "14");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.active_sketch, None);
    assert_eq!((h.app.cam.target, h.app.cam.distance), camera, "the view stays put");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert!((plate_max(&h)[1] - 14.0).abs() < 1e-6, "the extrude follows: {:?}", plate_max(&h));
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert!((plate_max(&h)[1] - 10.0).abs() < 1e-6, "undo restores it");
}

#[test]
fn double_clicking_another_shown_dimension_opens_it_from_the_model_view() {
    let (mut h, _) = shown_dimensions();
    let first = model_text(&h, "d1");
    h.step(&json!({"click":first,"double":true})).unwrap();
    assert!(crate::dim_view::editing());
    h.frames(40);
    let second = model_text(&h, "d2");
    h.step(&json!({"click":second,"double":true})).unwrap();
    h.frames(40);
    assert!(crate::dim_view::editing() && h.widget("Dimension: d2").is_some(), "d2 is open: {}", h.call("ui.inspect", json!({})));
    let d1 = h.app.session.doc.param("d1").unwrap().expr.clone();
    assert!(!d1.contains("d2"), "nothing was inserted into d1: {d1}");
    type_value(&mut h, "14");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "14");
    assert_eq!(h.app.session.doc.param("d1").unwrap().expr, d1);
    crate::dim_view::cancel();
}

/// The plate of [`shown_dimensions`] as a design leaves it: the extruded sketch hidden, no
/// dimensions shown. Returns the harness and the extrude's id.
fn plate_without_dimensions() -> (Harness, u64) {
    let (mut h, sketch) = shown_dimensions();
    crate::browser::set_sketch_visible(&mut h.app, sketch, false);
    h.app.session.visibility.shown_dimensions.clear();
    h.settle();
    assert!(crate::dim_view::model_drawn().is_empty());
    let extrude = h.app.session.doc.features.last().unwrap().id;
    (h, extrude)
}

/// The values and dimensions Edit Dimensions shows are one design's: on another tab, whose feature
/// and sketch have the same ids, nothing of that design's is shown, and they are back on return.
#[test]
fn edit_dimensions_stays_with_its_design() {
    crate::feature_dims::cancel();
    let (mut h, extrude) = plate_without_dimensions();
    let sketch = crate::context_menu::feature_and_sketch(&h.app, Some(extrude)).1;
    let first = h.app.docs.active_tab();
    // A second design with the same plate, so the same ids.
    h.app.start("file.new");
    let other = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,-4]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":other,"distance":5})).unwrap();
    let second = h.app.docs.active_tab();
    assert!(crate::documents::select_tab(&mut h.app, first));
    h.settle();

    let item = crate::ui_kit::Item::action("ui.editDimensions", "Edit Dimensions", "dimension").with(json!({"sketch": sketch, "feature": extrude}));
    edit_dimensions(&mut h, &[item]);
    assert!(!crate::dim_view::model_drawn().is_empty());
    assert!(crate::documents::select_tab(&mut h.app, second));
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, None, "the other design shows no feature's values");
    assert_eq!(h.app.viewport.edit_dimensions, None, "and no sketch's dimensions");
    assert!(crate::dim_view::model_drawn().is_empty());
    assert!(crate::documents::select_tab(&mut h.app, first));
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, Some(extrude), "the first design shows them as it was left");
    assert_eq!(h.app.viewport.edit_dimensions, sketch);
}

/// Run the Edit Dimensions entry of a menu.
fn edit_dimensions(h: &mut Harness, items: &[crate::ui_kit::Item]) {
    let item = items.iter().find(|i| i.id == "ui.editDimensions").expect("the menu has Edit Dimensions");
    assert!(item.enabled);
    crate::context_menu::run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
    h.settle();
}

/// Edit Dimensions on a feature shows its used-up sketch's dimensions for now (#6642): nothing
/// is saved and no undo step is added. Several values can be changed one after the other, each
/// one undo step, and Esc hides the dimensions again.
#[test]
fn edit_dimensions_on_a_feature_shows_its_sketch_dimensions_until_esc() {
    let (mut h, extrude) = plate_without_dimensions();
    let saved = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Feature { id: extrude });
    edit_dimensions(&mut h, &items);
    assert_eq!(crate::dim_view::model_drawn().len(), 2, "both dimensions are shown");
    assert_eq!(h.app.session.doc.to_json(), saved, "showing them is not saved in the design");
    assert_eq!(h.app.session.undo.len(), undo, "showing them is no undo step");
    for (param, value, max) in [("d2", "14", [20.0, 14.0]), ("d1", "30", [30.0, 14.0])] {
        let at = model_text(&h, param);
        h.step(&json!({"click":at,"double":true})).unwrap();
        assert!(crate::dim_view::editing(), "the double-click opens {param}");
        type_value(&mut h, value);
        h.step(&json!({"key":"Enter"})).unwrap();
        h.settle();
        assert_eq!(plate_max(&h), max, "the extrude follows {param}");
    }
    assert_eq!(h.app.session.undo.len(), undo + 2, "one undo step per value");
    assert_eq!(h.app.session.active_sketch, None, "the sketch is not edited");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.settle();
    assert!(crate::dim_view::model_drawn().is_empty(), "Esc hides them");
    assert_eq!(h.app.viewport.edit_dimensions, None);
}

/// The timeline row's Edit Dimensions does the same; a click on empty space or the start of a
/// command hides the dimensions, and Show Dimension's own list is left alone.
#[test]
fn edit_dimensions_hide_on_a_click_on_empty_space_or_a_command() {
    let (mut h, extrude) = plate_without_dimensions();
    let items = crate::timeline::feature_items(&h.app, extrude);
    edit_dimensions(&mut h, &items);
    assert_eq!(crate::dim_view::model_drawn().len(), 2);
    h.step(&json!({"click":{"world":[-15.0, 25.0, 0.0]}})).unwrap();
    h.settle();
    assert!(crate::dim_view::model_drawn().is_empty(), "a click on empty space hides them");
    edit_dimensions(&mut h, &items);
    assert_eq!(crate::dim_view::model_drawn().len(), 2);
    h.app.start("solid.fillet");
    h.settle();
    assert!(crate::dim_view::model_drawn().is_empty(), "a command hides them");
    assert!(h.app.session.visibility.shown_dimensions.is_empty());
}

/// The plate's sketch, the one the extrude used up.
fn plate_sketch(h: &Harness) -> u64 {
    h.app.session.doc.features.iter().find(|f| f.name.starts_with("Sketch")).unwrap().id
}

/// Run the plate's sketch's Show Dimension (or Hide Dimension) from its menu.
fn toggle_sketch_dimensions(h: &mut Harness, sketch: u64) {
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Sketch { id: sketch });
    let item = items.iter().find(|i| i.id == "ui.sketchDims").expect("the sketch's menu has Show Dimension");
    crate::context_menu::run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
    h.settle();
}

/// The plate of [`shown_dimensions`] as the extrude leaves it: its sketch used up, and so hidden,
/// with neither eye set by the user, and no dimensions shown. Returns the harness and the sketch.
fn plate_used_up() -> (Harness, u64) {
    let (mut h, sketch) = shown_dimensions();
    let v = &mut h.app.session.visibility;
    v.shown_sketches.retain(|x| *x != sketch);
    v.hidden_sketches.retain(|x| *x != sketch);
    v.shown_dimensions.clear();
    h.settle();
    assert!(!crate::browser::sketch_visible(&h.app, sketch), "the extrude hid its sketch");
    assert!(crate::dim_view::model_drawn().is_empty());
    (h, sketch)
}

/// Show Dimension on a sketch an Extrude used up, and so hid, draws its dimensions: that is when
/// they are asked for. Hide Dimension takes them away again.
#[test]
fn show_dimension_on_a_used_up_sketch_draws_its_dimensions() {
    let (mut h, sketch) = plate_used_up();
    assert!(!crate::browser::sketch_visible(&h.app, sketch), "the extrude hid its sketch");
    toggle_sketch_dimensions(&mut h, sketch);
    assert_eq!(h.app.session.visibility.shown_dimensions, [sketch]);
    assert_eq!(crate::dim_view::model_drawn().len(), 2, "both dimensions are drawn on the hidden sketch");
    assert_eq!(model_text_shape(&h, "d1").galley.text(), "fx: 20.00 mm");
    assert_eq!(model_text_shape(&h, "d2").galley.text(), "10.00 mm");
    assert!(!crate::browser::sketch_visible(&h.app, sketch), "the sketch itself stays hidden");

    toggle_sketch_dimensions(&mut h, sketch);
    assert!(h.app.session.visibility.shown_dimensions.is_empty());
    assert!(crate::dim_view::model_drawn().is_empty(), "Hide Dimension hides them");
}

/// A sketch the user hid with its eye keeps its dimensions hidden too, Show Dimension on or not;
/// showing the sketch again draws them.
#[test]
fn show_dimension_on_a_sketch_hidden_with_its_eye_draws_nothing() {
    let (mut h, _) = plate_without_dimensions();
    let sketch = plate_sketch(&h);
    assert!(h.app.session.visibility.hidden_sketches.contains(&sketch), "the eye hid it");
    toggle_sketch_dimensions(&mut h, sketch);
    assert_eq!(h.app.session.visibility.shown_dimensions, [sketch]);
    assert!(crate::dim_view::model_drawn().is_empty(), "the eye-hidden sketch draws no dimensions");
    crate::browser::set_sketch_visible(&mut h.app, sketch, true);
    h.settle();
    assert_eq!(crate::dim_view::model_drawn().len(), 2, "shown again, its dimensions draw");
}

/// Edit Dimensions on the extrude whose used-up sketch already has Show Dimension on draws the
/// sketch's dimensions with the extrude's own Distance, and Esc leaves the shown ones drawn.
#[test]
fn edit_dimensions_on_a_feature_keeps_its_shown_sketch_dimensions() {
    let (mut h, sketch) = plate_used_up();
    let extrude = h.app.session.doc.features.last().unwrap().id;
    toggle_sketch_dimensions(&mut h, sketch);
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Feature { id: extrude });
    edit_dimensions(&mut h, &items);
    assert_eq!(h.app.viewport.edit_feature, Some(extrude));
    assert_eq!(crate::dim_view::model_drawn().len(), 2, "the sketch's dimensions show with the extrude's");
    assert_eq!(model_text_shape(&h, "d1").galley.text(), "fx: 20.00 mm");
    assert_eq!(model_text_shape(&h, "d2").galley.text(), "10.00 mm");
    let distance = crate::feature_dims::inputs(&h.app, extrude).into_iter().find(|v| v.label == "Distance").unwrap().name;
    assert!(crate::scenario::handle_at(&format!("feature_value:{distance}")).is_some(), "the extrude's Distance shows");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.settle();
    assert_eq!(h.app.viewport.edit_dimensions, None);
    assert_eq!(crate::dim_view::model_drawn().len(), 2, "Show Dimension's own stay drawn");
}

/// The plate's height along z, to a thousandth of a millimetre.
fn plate_height(h: &Harness) -> f64 {
    let b = h.app.session.world_state().unwrap().body("Plate").unwrap().mesh().bounds();
    ((b.max.z - b.min.z) * 1000.0).round() / 1000.0
}

/// Edit Dimensions on the plate's top face, seen from the iso view: the feature's own values
/// show with its sketch's dimensions. Returns the Distance's parameter.
fn plate_values_shown() -> (Harness, String) {
    crate::feature_dims::cancel();
    let (mut h, extrude) = plate_without_dimensions();
    h.call("ui.view", json!({"view":"iso"}));
    h.settle();
    h.step(&json!({"click":{"world":[10.0, 5.0, 5.0]}})).unwrap();
    h.settle();
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    edit_dimensions(&mut h, &items);
    assert_eq!(h.app.viewport.edit_feature, Some(extrude), "the face's feature: {:?}", h.app.session.selection);
    let distance = crate::feature_dims::inputs(&h.app, extrude).into_iter().find(|v| v.label == "Distance").unwrap().name;
    (h, distance)
}

/// Edit Dimensions on a face shows the extrude's Distance on the model with its sketch's
/// dimensions (#6642). Dragging its arrowhead up the extrude raises the plate in whole steps of
/// the dimension step, one undo step; a click on the value opens a box whose Enter changes it,
/// one more undo step, and Escape there leaves it as it was.
#[test]
fn edit_dimensions_shows_an_extrudes_distance_to_drag_or_type() {
    let (mut h, distance) = plate_values_shown();
    assert_eq!(crate::dim_view::model_drawn().len(), 2, "the sketch's dimensions show too");
    let grip = crate::scenario::handle_at(&format!("feature_value:{distance}")).expect("the Distance has an arrowhead to drag");
    assert_eq!(plate_height(&h), 5.0);
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [[grip.x, grip.y], [grip.x, grip.y - 60.0]], "steps": 6})).unwrap();
    h.settle();
    let raised = plate_height(&h);
    assert!(raised > 6.0, "dragging the arrowhead up the extrude raises the plate: {raised}");
    assert_eq!(raised, raised.round(), "in whole steps of the 1 mm dimension step");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert!(h.app.viewport.edit_feature.is_some(), "the values stay shown");

    let text = crate::scenario::handle_at(&format!("feature_value_text:{distance}")).unwrap();
    h.step(&json!({"click": [text.x, text.y]})).unwrap();
    h.frames(2);
    assert!(crate::feature_dims::editing(), "a click on the value opens the box");
    crate::feature_dims::set_text("30");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.settle();
    assert!(!crate::feature_dims::editing());
    assert_eq!(plate_height(&h), raised, "Escape leaves it as it was");
    assert!(h.app.viewport.edit_feature.is_some(), "Escape in the box keeps the values shown");

    let text = crate::scenario::handle_at(&format!("feature_value_text:{distance}")).unwrap();
    h.step(&json!({"click": [text.x, text.y]})).unwrap();
    h.frames(2);
    crate::feature_dims::set_text("8");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert_eq!(plate_height(&h), 8.0, "a bare number is in the design's unit");
    assert_eq!(h.app.session.undo.len(), undo + 2, "one more undo step");
    assert_eq!(h.app.session.active_sketch, None);
    assert!(h.app.dialog.is_none(), "no window opens");

    h.step(&json!({"key": "Escape"})).unwrap();
    h.settle();
    assert!(crate::scenario::handle_at(&format!("feature_value:{distance}")).is_none(), "Esc hides the values");
    assert_eq!(h.app.viewport.edit_feature, None);
}

/// #42084: Ctrl+S in the box of a value shown on the model, and in a sketch dimension's box,
/// takes what is typed and saves it, where leaving the box by Tab drops it.
#[test]
fn ctrl_s_in_a_value_box_in_the_view_saves_what_is_typed() {
    let (mut h, distance) = plate_values_shown();
    let path = h.dir.join("plate.sc");
    h.app.run("file.save_as", json!({"path":path})).unwrap();
    h.settle();
    let text = crate::scenario::handle_at(&format!("feature_value_text:{distance}")).unwrap();
    h.step(&json!({"click": [text.x, text.y]})).unwrap();
    h.frames(2);
    crate::feature_dims::set_text("8");
    h.step(&json!({"key":"S","cmd":true})).unwrap();
    h.frames(6);
    h.settle();
    assert_eq!(plate_height(&h), 8.0);
    assert!(!h.app.session.is_dirty(), "{:?}", h.app.status);
    // Long enough after the first click to be no double-click.
    h.frames(60);
    let text = crate::scenario::handle_at(&format!("feature_value_text:{distance}")).unwrap();
    h.step(&json!({"click": [text.x, text.y]})).unwrap();
    h.frames(2);
    crate::feature_dims::set_text("12 +");
    h.step(&json!({"key":"S","cmd":true})).unwrap();
    h.frames(6);
    h.settle();
    let error = h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.starts_with("The design was not saved"));
    assert!(error, "{:?}", h.app.status);
    assert!(crate::feature_dims::editing(), "a refused value stays in its box");
    assert_eq!(plate_height(&h), 8.0);
    crate::feature_dims::cancel();

    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
    let path = h.dir.join("line.sc");
    h.app.run("file.save_as", json!({"path":path})).unwrap();
    h.settle();
    for (text, saved) in [("25", true), ("12 +", false)] {
        crate::dim_view::edit_param(&h.app, "d1");
        h.frames(5);
        type_value(&mut h, text);
        h.step(&json!({"key":"S","cmd":true})).unwrap();
        h.frames(6);
        h.settle();
        let error = h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.starts_with("The design was not saved"));
        assert_eq!(error, !saved, "{text}: {:?}", h.app.status);
        assert_eq!(crate::dim_view::editing(), !saved, "{text}: a refused value stays in its box");
        assert!((h.app.session.doc.eval("d1", solidcraft_engine::doc::expr::Kind::Length).unwrap() - 25.).abs() < 1e-6);
        assert!(!h.app.session.is_dirty(), "{text}: 25 is saved, and 12 + changed nothing");
    }
    crate::dim_view::cancel();
}

/// A click on a value shown on the model opens its box with the value selected: typing replaces
/// it rather than adding to it (T-7754).
#[test]
fn a_value_box_opened_on_the_model_selects_its_value() {
    let (mut h, distance) = plate_values_shown();
    for typed in ["8", "6"] {
        let text = crate::scenario::handle_at(&format!("feature_value_text:{distance}")).unwrap();
        h.step(&json!({"click": [text.x, text.y]})).unwrap();
        h.frames(2);
        assert!(crate::feature_dims::editing(), "a click on the value opens the box");
        h.step(&json!({"text": typed})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!(plate_height(&h), typed.parse::<f64>().unwrap(), "typing {typed} replaced the value, each time the box opens");
    }
}

/// A value box on the model opened, closed with Escape before anything is typed, and opened
/// again still has its value selected: typing 8 makes the value 8, not "12mm8" (T-7754).
#[test]
fn a_value_box_reopened_after_escape_selects_its_value_again() {
    let (mut h, distance) = plate_values_shown();
    let before = plate_height(&h);
    assert_ne!(before, 8.0, "the plate starts at another height");
    let open = |h: &mut Harness| {
        let text = crate::scenario::handle_at(&format!("feature_value_text:{distance}")).unwrap();
        h.step(&json!({"click": [text.x, text.y]})).unwrap();
        h.frames(2);
        assert!(crate::feature_dims::editing(), "a click on the value opens the box");
    };
    open(&mut h);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.settle();
    assert!(!crate::feature_dims::editing(), "Escape closes the box");
    assert_eq!(plate_height(&h), before, "Escape leaves the value as it was");
    open(&mut h);
    h.step(&json!({"text": "8"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert_eq!(plate_height(&h), 8.0, "typing 8 into the reopened box replaced the value");
}

/// The Selection mode menu's "Show dimensions on click" row, ticked or not.
fn dimensions_on_click_row(h: &Harness) -> crate::ui_kit::Item {
    crate::context_menu::items(&h.app, &crate::context_menu::Target::SelectionMode)
        .into_iter()
        .find(|i| i.id == "select.dimensions_on_click")
        .expect("the Selection mode menu has the row")
}

/// Off by default, a plain click on a face only selects it. The Selection mode menu's row turns
/// on that it also shows the dimensions that made it, with nothing saved and no undo step: the
/// extrude's Distance and its sketch's dimensions. A click on empty space hides them, nothing
/// shows while a command's window is open, and the row turns it off again.
#[test]
fn a_click_on_a_face_shows_the_dimensions_that_made_it() {
    crate::feature_dims::cancel();
    let (mut h, extrude) = plate_without_dimensions();
    h.call("ui.view", json!({"view":"iso"}));
    h.settle();
    assert!(!crate::prefs::Prefs::default().dimensions_on_face_click, "off by default");
    h.step(&json!({"click":{"world":[10.0, 5.0, 5.0]}})).unwrap();
    h.settle();
    assert!(matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::Face { .. }]), "the face is selected");
    assert_eq!(h.app.viewport.edit_feature, None, "and nothing more while it is off");

    let row = dimensions_on_click_row(&h);
    assert_eq!(row.checked, Some(false), "the row is not ticked");
    h.app.run(&row.id, row.params.clone().unwrap_or_default()).unwrap();
    assert!(h.app.preferences.dimensions_on_face_click, "the row turns it on");
    assert_eq!(dimensions_on_click_row(&h).checked, Some(true), "and is ticked");

    let saved = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"world":[30.0, -40.0, 0.0]}})).unwrap();
    h.settle();
    h.step(&json!({"click":{"world":[10.0, 5.0, 5.0]}})).unwrap();
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, Some(extrude), "the top face's extrude");
    assert_eq!(crate::dim_view::model_drawn().len(), 2, "and its sketch's dimensions");
    let distance = crate::feature_dims::inputs(&h.app, extrude).into_iter().find(|v| v.label == "Distance").unwrap().name;
    assert!(crate::scenario::handle_at(&format!("feature_value:{distance}")).is_some(), "the Distance has its arrowhead");
    assert!(matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::Face { .. }]), "the face is selected as before");
    assert_eq!(h.app.session.doc.to_json(), saved, "showing them is not saved");
    assert_eq!(h.app.session.undo.len(), undo, "showing them is no undo step");

    h.step(&json!({"click":{"world":[30.0, -40.0, 0.0]}})).unwrap();
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, None, "a click on empty space hides them");
    assert!(crate::dim_view::model_drawn().is_empty());

    h.app.start("solid.fillet");
    h.settle();
    h.step(&json!({"click":{"world":[10.0, 5.0, 5.0]}})).unwrap();
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, None, "a click inside a command picks for it");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.app.dialog = None;
    h.settle();

    // A sketch picked (its row, or its curve or profile in the view) shows its own dimensions,
    // with no feature's values.
    let sketch = crate::context_menu::feature_and_sketch(&h.app, Some(extrude)).1.expect("the extrude's sketch");
    crate::feature_dims::clicked(&mut h.app, Some(&solidcraft_engine::Sel::Feature { id: sketch }), None);
    h.settle();
    assert_eq!(h.app.viewport.edit_dimensions, Some(sketch), "the sketch's dimensions show");
    assert_eq!(h.app.viewport.edit_feature, None, "and no feature's values");
    assert_eq!(crate::dim_view::model_drawn().len(), 2);
    crate::feature_dims::clicked(&mut h.app, None, Some(sketch));
    assert_eq!(h.app.viewport.edit_dimensions, Some(sketch), "a click on one of its curves too");
    crate::feature_dims::clicked(&mut h.app, None, None);
    assert_eq!(h.app.viewport.edit_dimensions, None, "a click on nothing hides them");

    // A feature picked whole (its row, or the Features selection mode) shows what a click on
    // one of its faces does: its values and its sketch's dimensions.
    crate::feature_dims::clicked(&mut h.app, Some(&solidcraft_engine::Sel::Feature { id: extrude }), None);
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, Some(extrude), "the extrude's values");
    assert_eq!(h.app.viewport.edit_dimensions, Some(sketch), "and its sketch's dimensions");
    assert!(crate::scenario::handle_at(&format!("feature_value:{distance}")).is_some(), "with the Distance's arrowhead");
    h.app.run("select.mode", json!({"mode": "features"})).unwrap();
    h.step(&json!({"click":{"world":[30.0, -40.0, 0.0]}})).unwrap();
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, None);
    h.step(&json!({"click":{"world":[10.0, 5.0, 5.0]}})).unwrap();
    h.settle();
    assert!(matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::Feature { .. }]), "{:?}", h.app.session.selection);
    assert_eq!(h.app.viewport.edit_feature, Some(extrude), "a click in the Features mode shows them too");
    h.app.run("select.mode", json!({"mode": "faces"})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, None, "Esc hides them");

    // The row again turns it off: the click only selects.
    let row = dimensions_on_click_row(&h);
    h.app.run(&row.id, row.params.clone().unwrap_or_default()).unwrap();
    assert!(!h.app.preferences.dimensions_on_face_click);
    h.step(&json!({"click":{"world":[10.0, 5.0, 5.0]}})).unwrap();
    h.settle();
    assert!(matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::Face { .. }]), "the face is selected");
    assert_eq!(h.app.viewport.edit_feature, None, "with it off a click shows nothing");
}

/// With the dimensions shown, a double-click on a feature value opens the box to type in, not
/// the feature's window; and a command started during an arrowhead's drag gives the drag up.
#[test]
fn a_double_click_on_a_feature_value_opens_no_window_and_a_command_ends_its_drag() {
    let (mut h, distance) = plate_values_shown();
    let height = plate_height(&h);
    let text = crate::scenario::handle_at(&format!("feature_value_text:{distance}")).unwrap();
    h.step(&json!({"click": [text.x, text.y], "double": true})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none(), "no Extrude window opens");
    assert!(crate::feature_dims::editing(), "the box to type in is open");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.settle();

    let grip = crate::scenario::handle_at(&format!("feature_value:{distance}")).unwrap();
    let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    h.frame_with(vec![egui::Event::PointerMoved(grip)]);
    h.frame_with(vec![button(grip, true)]);
    let end = grip - egui::vec2(0.0, 40.0);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(grip - egui::vec2(0.0, 10.0 * k as f32))]);
    }
    assert!(crate::feature_dims::dragging(), "the arrowhead is held");
    h.app.start("solid.fillet");
    h.frame_with(vec![button(end, false)]);
    h.settle();
    assert!(!crate::feature_dims::dragging());
    assert_eq!(plate_height(&h), height, "the release after the command started changes nothing");
}

/// Ctrl/Cmd held on a feature value's arrowhead drags it free of the dimension step; Alt does
/// not take the arrowhead, as Assemble turns a part with Alt.
#[test]
fn ctrl_drags_a_feature_value_free_of_the_step_and_alt_leaves_it() {
    let (mut h, distance) = plate_values_shown();
    h.app.preferences.dimension_step_mm = 5.0;
    let grip = crate::scenario::handle_at(&format!("feature_value:{distance}")).unwrap();
    let button = |pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    let alt = egui::Modifiers::ALT;
    h.frame_with_modifiers(vec![egui::Event::PointerMoved(grip)], alt);
    h.frame_with_modifiers(vec![button(grip, true, alt)], alt);
    for k in 1..=4 {
        h.frame_with_modifiers(vec![egui::Event::PointerMoved(grip - egui::vec2(0.0, 9.0 * k as f32))], alt);
    }
    assert!(!crate::feature_dims::dragging(), "Alt leaves the arrowhead");
    h.frame_with_modifiers(vec![button(grip - egui::vec2(0.0, 36.0), false, alt)], alt);
    h.frame_with_modifiers(vec![], egui::Modifiers::default());
    h.settle();

    let height = plate_height(&h);
    let ctrl = egui::Modifiers::COMMAND;
    h.frame_with_modifiers(vec![egui::Event::PointerMoved(grip)], ctrl);
    h.frame_with_modifiers(vec![button(grip, true, ctrl)], ctrl);
    let end = grip - egui::vec2(0.0, 37.0);
    for k in 1..=4 {
        h.frame_with_modifiers(vec![egui::Event::PointerMoved(grip - egui::vec2(0.0, 9.25 * k as f32))], ctrl);
    }
    assert!(crate::feature_dims::dragging(), "Ctrl/Cmd takes the arrowhead");
    h.frame_with_modifiers(vec![button(end, false, ctrl)], ctrl);
    h.frame_with_modifiers(vec![], egui::Modifiers::default());
    h.settle();
    let free = plate_height(&h);
    assert!(free > height, "the drag up raised the plate: {height} to {free}");
    assert!((free / 5.0 - (free / 5.0).round()).abs() > 1e-3, "free of the 5 mm step: {free}");
}

/// A click on a face of a body nobody named does not work its face names out on the window thread:
/// nothing shows at first, and the values of the face's own feature once a thread has worked the
/// names out. A click elsewhere meanwhile drops the wait.
#[test]
fn a_click_on_a_body_nobody_named_shows_its_values_once_the_names_are_known() {
    use solidcraft_engine::doc::naming::{face_names, face_names_ready};
    crate::feature_dims::cancel();
    let plate = || {
        let mut h = Harness::new();
        h.app.run("select.dimensions_on_click", json!({"on": true})).unwrap();
        h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "name": "Plate"})).unwrap();
        let hole = h.app.run("solid.hole", json!({"position": [30, 20, 10], "diameter": 8, "depth": "10 mm", "name": "Drill"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        // Exact names of the cut can already be resolved when its evaluation is cached.
        // An in-place Move retains its naming history instead of detaching it for the cache,
        // giving the click a genuinely unnamed body while keeping the hole as the wall's maker.
        let body = crate::open_meshing::still_world(&h.app).bodies.first().unwrap().name.clone();
        h.app.run("solid.move", json!({"bodies": [body], "translate": [1, 0, 0]})).unwrap();
        (h, hole)
    };
    // The hole's wall, found on a second plate, so nobody asks the first one for its names.
    let (twin, made) = plate();
    let twin = crate::open_meshing::still_world(&twin.app);
    let wall = face_names(twin.bodies.first().unwrap())
        .iter()
        .position(|name| solidcraft_engine::doc::persistent_name::made_by(name) == Some(made))
        .expect("the hole's wall");

    let (mut h, hole) = plate();
    crate::timeline::finish_naming();
    let world = crate::open_meshing::still_world(&h.app);
    let body = world.bodies.first().unwrap();
    assert!(face_names_ready(body).is_none(), "the fixture must be unnamed before the click");
    let pick = solidcraft_engine::Sel::Face { body: body.name.clone(), index: wall, point: cad_values::Vec3::new(35.0, 20.0, 5.0) };
    h.app.session.selection = vec![pick.clone()];
    crate::feature_dims::clicked(&mut h.app, Some(&pick), None);
    assert!(face_names_ready(body).is_none(), "the click worked the names out");
    assert_eq!(h.app.viewport.edit_feature, None, "nothing shows at first");
    crate::feature_dims::show_waiting(&mut h.app);
    assert_eq!(h.app.viewport.edit_feature, None);
    assert!(crate::timeline::name_followed(&h.app), "a thread works the names out");
    crate::timeline::finish_naming();
    crate::feature_dims::show_waiting(&mut h.app);
    assert_eq!(h.app.viewport.edit_feature, Some(hole), "then the hole's values");

    let (mut h, _) = plate();
    h.app.session.selection = vec![pick.clone()];
    crate::feature_dims::clicked(&mut h.app, Some(&pick), None);
    assert!(crate::feature_dims::waiting_body().is_some());
    crate::feature_dims::clicked(&mut h.app, None, None);
    assert_eq!(crate::feature_dims::waiting_body(), None, "a click elsewhere drops the wait");
}

/// An edge picked shows the dimensions of the feature that cut it: a hole's rim, between the
/// plate's top and the hole's wall, shows the hole's values, not the plate's.
#[test]
fn a_click_on_an_edge_shows_the_feature_that_cut_it() {
    crate::feature_dims::cancel();
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "name": "Plate"})).unwrap();
    let hole = h.app.run("solid.hole", json!({"position": [30, 20, 10], "diameter": 8, "depth": "10 mm", "name": "Drill"})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    h.app.run("select.dimensions_on_click", json!({"on": true})).unwrap();
    h.settle();
    let st = crate::open_meshing::still_world(&h.app);
    let body = st.bodies.first().unwrap();
    let names = solidcraft_engine::doc::naming::edge_names(body);
    // The rim: an edge whose faces are the plate's and the hole's.
    let made = |name: &str| name.split('|').filter_map(solidcraft_engine::doc::persistent_name::made_by).collect::<Vec<_>>();
    let rim = names
        .iter()
        .position(|n| {
            let m = made(n);
            m.contains(&hole) && m.iter().any(|f| *f != hole)
        })
        .expect("the hole's rim");
    let edge = solidcraft_engine::Sel::Edge { body: body.name.clone(), index: rim, point: cad_values::Vec3::new(34.0, 20.0, 10.0) };
    drop(st);
    crate::feature_dims::clicked(&mut h.app, Some(&edge), None);
    assert_eq!(h.app.viewport.edit_feature, Some(hole), "the hole's values, not the plate's");
    let labels: Vec<_> = crate::feature_dims::inputs(&h.app, hole).iter().map(|v| v.label).collect();
    assert_eq!(labels, ["Depth"], "of a hole's many values only its depth shows");

    // A through-all hole has no depth: it shows nothing.
    let through = h.app.run("solid.hole", json!({"position": [10, 10, 10], "diameter": 5, "name": "Through"})).unwrap()["feature"].as_u64().unwrap();
    h.settle();
    assert!(crate::feature_dims::inputs(&h.app, through).is_empty(), "{:?}", crate::feature_dims::inputs(&h.app, through));
}

/// In an assembly a click on a component's face picks it and shows no dimensions: there a click
/// picks parts to move and join. With the component active, a click on its face shows them.
#[test]
fn a_click_on_a_face_in_an_assembly_shows_dimensions_only_in_the_active_part() {
    crate::feature_dims::cancel();
    let mut h = Harness::new();
    for (name, x) in [("Plate", 0), ("Block", 80)] {
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
    }
    assert!(solidcraft_engine::doc::drawing::template::is_assembly(&h.app.session.doc));
    h.app.run("select.dimensions_on_click", json!({"on": true})).unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.settle();
    h.step(&json!({"click":{"world":[10.0, 10.0, 10.0]}})).unwrap();
    h.settle();
    assert!(!h.app.session.selection.is_empty(), "the click picks");
    assert_eq!(h.app.viewport.edit_feature, None, "and shows no dimensions");

    h.app.run("component.activate", json!({"component": "Plate"})).unwrap();
    h.settle();
    h.step(&json!({"click":{"world":[10.0, 10.0, 10.0]}})).unwrap();
    h.settle();
    assert!(h.app.viewport.edit_feature.is_some(), "a face of the active part shows its box's values");
    h.step(&json!({"click":{"world":[90.0, 10.0, 10.0]}})).unwrap();
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, None, "a face of another component does not");

    // A body of the design itself, while no component is active: the top level is the active
    // part, so its face shows its values; a component's face still does not.
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 0, 0], "name": "Base"})).unwrap();
    h.settle();
    h.step(&json!({"click":{"world":[50.0, 10.0, 10.0]}})).unwrap();
    h.settle();
    let at = h.at(&json!({"world": [50.0, 10.0, 10.0]}));
    assert!(
        h.app.viewport.edit_feature.is_some(),
        "a face of the design's own body shows its values: selection {:?}, active {}, at {at:?}",
        h.app.session.selection,
        h.app.session.active_component,
    );
    h.step(&json!({"click":{"world":[90.0, 10.0, 10.0]}})).unwrap();
    h.settle();
    assert_eq!(h.app.viewport.edit_feature, None, "a component's face does not");
}

/// A Distance that reads a parameter keeps it: the box takes a new expression, but there is no
/// arrowhead to drag, which would replace the parameter with a number.
#[test]
fn an_extrude_distance_from_a_parameter_has_no_handle_to_drag() {
    let (mut h, distance) = plate_values_shown();
    h.app.run("parameters.add", json!({"name":"depth","expression":"6 mm"})).unwrap();
    h.app.run("parameters.change", json!({"name": distance, "expression":"depth"})).unwrap();
    h.settle();
    assert_eq!(plate_height(&h), 6.0);
    assert!(crate::scenario::handle_at(&format!("feature_value:{distance}")).is_none(), "no handle for an expression");
    let text = crate::scenario::handle_at(&format!("feature_value_text:{distance}")).expect("the value still shows");
    h.step(&json!({"click": [text.x, text.y]})).unwrap();
    h.frames(2);
    assert!(crate::feature_dims::editing());
    crate::feature_dims::set_text("depth + 1");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert_eq!(plate_height(&h), 7.0, "an expression is kept as typed");
}

/// A fillet has no sketch, but Edit Dimensions on it lists its radius by the edge it rounds, and
/// a typed value changes it, one undo step.
#[test]
fn edit_dimensions_on_a_fillet_lists_its_radius_to_type() {
    crate::feature_dims::cancel();
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20,"corner":[0,0,0],"body_name":"Block"})).unwrap();
    let fillet = h.app.run("solid.fillet", json!({"edges":[[20,10,20]],"radius":2})).unwrap()["feature"].as_u64().unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.settle();
    let items = crate::timeline::feature_items(&h.app, fillet);
    edit_dimensions(&mut h, &items);
    let radius = crate::feature_dims::inputs(&h.app, fillet).into_iter().find(|v| v.label == "Radius").expect("the fillet has a Radius").name;
    assert!(crate::scenario::handle_at(&format!("feature_value:{radius}")).is_none(), "no line to drag along");
    let text = crate::scenario::handle_at(&format!("feature_value_text:{radius}")).expect("the radius is listed by its edge");
    let volume = |h: &Harness| h.app.session.world_state().unwrap().body("Block").unwrap().volume().unwrap();
    let before = volume(&h);
    let undo = h.app.session.undo.len();
    h.step(&json!({"click": [text.x, text.y]})).unwrap();
    h.frames(2);
    assert!(crate::feature_dims::editing());
    crate::feature_dims::set_text("4");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    // A round of radius r along a 20 mm edge takes (1 - π/4) r² × 20 off the block.
    let cut = |r: f64| (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 20.0;
    let after = volume(&h);
    assert!(((before - after) - (cut(4.0) - cut(2.0))).abs() < 1e-6, "radius 2 to 4: {before} to {after}");
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

/// A sketch seen nearly edge-on, with one of its directions pointing at the eye, keeps its
/// dimensions near the sketch: shown on a finished sketch (Show Dimensions) and on the sketch
/// being edited. The text sizes in millimetres came from that foreshortened direction alone, so
/// the extension lines ran far across the window and over the panels (#14826).
#[test]
fn a_sketch_seen_edge_on_keeps_its_dimension_lines_near_it() {
    fn points(s: &egui::Shape, colour: egui::Color32, out: &mut Vec<egui::Pos2>) {
        match s {
            egui::Shape::LineSegment { points, stroke } if stroke.color == colour => out.extend(points),
            egui::Shape::Path(p) if p.stroke.color == egui::epaint::ColorMode::Solid(colour) => out.extend(&p.points),
            egui::Shape::Vec(v) => v.iter().for_each(|s| points(s, colour, out)),
            _ => {}
        }
    }
    let (mut h, sketch) = shown_dimensions();
    // The sketch's x direction at the eye: level with the sketch, and the reporter's 1° above it.
    h.app.cam.yaw = -std::f64::consts::FRAC_PI_2;
    for editing in [false, true] {
        if editing {
            h.app.run("sketch.edit", json!({"sketch":sketch})).unwrap();
        }
        for pitch in [0.0, 0.017_454_589_843_749_955] {
            h.app.cam.pitch = pitch;
            h.settle();
            h.frames(2);
            let view = h.app.viewport.rect.expect("the viewport is laid out");
            let mut drawn = Vec::new();
            h.shapes.iter().for_each(|s| points(&s.shape, solidcraft_theme::Tokens::get().dimension, &mut drawn));
            assert!(!drawn.is_empty(), "the dimensions are drawn (editing: {editing}, pitch {pitch})");
            let far = drawn.iter().filter(|p| !view.expand(50.0).contains(**p)).collect::<Vec<_>>();
            assert!(far.is_empty(), "dimension lines run out of the view {view:?} (editing: {editing}, pitch {pitch}): {far:?}");
        }
    }
}

/// A dimension is still sized, from the direction that does reach the screen, when one of the
/// sketch's x and y directions does not project (for example it ends behind the eye).
#[test]
fn a_dimension_is_sized_from_whichever_direction_reaches_the_screen() {
    use crate::dim_view::mm_per_pixel;
    use cad_values::Vec2;
    let at = Vec2::new(3.0, 4.0);
    // 1 mm along x is 4 px, 1 mm along y is 2 px.
    let screen = |p: Vec2| egui::Pos2::new(4.0 * p.x as f32, 2.0 * p.y as f32);
    assert_eq!(mm_per_pixel(|p| Some(screen(p)), at), Some(0.25), "the longer direction sizes it");
    let only_x = |p: Vec2| (p.y == at.y).then(|| screen(p));
    assert_eq!(mm_per_pixel(only_x, at), Some(0.25), "y does not project: x alone sizes it");
    let only_y = |p: Vec2| (p.x == at.x).then(|| screen(p));
    assert_eq!(mm_per_pixel(only_y, at), Some(0.5), "x does not project: y alone sizes it");
    let neither = |p: Vec2| (p.x == at.x && p.y == at.y).then(|| screen(p));
    assert_eq!(mm_per_pixel(neither, at), None, "no direction projects: no size");
    assert_eq!(mm_per_pixel(|_| None, at), None, "the point itself does not project");
}

/// #14121: Show Dimensions follows the same text size and colour preferences as the open sketch.
#[test]
fn shown_dimensions_follow_the_dimension_text_size_and_colour() {
    let (mut h, _) = shown_dimensions();
    let before = model_text_shape(&h, "d1");
    let custom = egui::Color32::from_rgb(0x12, 0x34, 0x56);
    h.call("ui.prefs", json!({"dimension_text_scale":2.0,"dimension_colour":[0x12,0x34,0x56]}));
    h.frames(2);
    let after = model_text_shape(&h, "d1");
    assert!(
        (after.galley.size().y - before.galley.size().y * 2.0).abs() <= 2.0,
        "the shown dimension's text height {} doubles to {}",
        before.galley.size().y,
        after.galley.size().y
    );
    assert_eq!(after.fallback_color, custom, "the shown dimension's value takes the custom colour");
}

#[test]
fn escape_cancels_a_shown_dimensions_value() {
    let (mut h, _) = shown_dimensions();
    let doc = h.app.session.doc.to_json();
    let at = model_text(&h, "d2");
    h.step(&json!({"click":at,"double":true})).unwrap();
    assert!(crate::dim_view::editing());
    type_value(&mut h, "30");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.settle();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.doc.to_json(), doc, "nothing changed");
    assert!((plate_max(&h)[1] - 10.0).abs() < 1e-6);
}

#[test]
fn a_parameter_driven_shown_dimension_edits_its_own_expression() {
    let (mut h, _) = shown_dimensions();
    let at = model_text(&h, "d1");
    h.step(&json!({"click":at,"double":true})).unwrap();
    assert!(crate::dim_view::editing());
    assert!(h.widget("width").is_some(), "the box shows the expression that drives it");
    type_value(&mut h, "width + 5");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.param("width").unwrap().expr, "20 mm", "the user parameter is left alone");
    assert_eq!(h.app.session.doc.param("d1").unwrap().expr, "width + 5");
    assert!((plate_max(&h)[0] - 25.0).abs() < 1e-6, "{:?}", plate_max(&h));
    assert_eq!(h.app.session.active_sketch, None);
}

#[test]
fn a_driven_shown_dimension_is_read_only() {
    let (mut h, sketch) = shown_dimensions();
    h.app.run("sketch.edit", json!({"sketch":sketch})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l3"],"driven":true,"text_at":[10,14]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    let id = h.app.session.world_state().unwrap().sketch(sketch).unwrap().sketch.constraints.iter().find(|c| c.driven).unwrap().id.clone();
    let (_, _, p) = crate::dim_view::model_drawn().into_iter().find(|(_, d, _)| *d == id).unwrap();
    let doc = h.app.session.doc.to_json();
    h.step(&json!({"click":[p.x, p.y],"double":true})).unwrap();
    assert!(!crate::dim_view::editing());
    assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains("driven")), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.to_json(), doc);
}

/// The value applies like any other change: the shell it breaks reports its error on the
/// timeline, and Undo brings back the value and the shell. The plate's 10 width taken to 3 leaves
/// no room inside two 2 thick walls. (A round wider than its face no longer breaks: a convex
/// round runs over the face's far edge, cut as if the face went on.)
#[test]
fn a_shown_dimension_that_breaks_a_later_feature_reports_it_and_undoes() {
    let (mut h, _) = shown_dimensions();
    h.app.run("solid.shell", json!({"faces":[[10,1,5]],"thickness":2,"name":"Hollow"})).unwrap();
    h.settle();
    let hollow = h.app.session.doc.features.iter().find(|f| f.name == "Hollow").unwrap().id;
    let failed = |h: &Harness| h.app.session.model.result(hollow).is_some_and(|r| r.error.is_some());
    assert!(!failed(&h));
    let before = h.app.session.doc.to_json();
    let at = model_text(&h, "d2");
    h.step(&json!({"click":at,"double":true})).unwrap();
    type_value(&mut h, "3");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "3");
    assert!(failed(&h), "the shell no longer has room and says so");
    assert_eq!(h.app.session.active_sketch, None);
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(!failed(&h), "undo brings the shell back");
}

/// Editing an existing dimension to `name = value` names its own parameter (#4071): `d1`
/// becomes `width`, set to the value, in one undo step, and opening it again shows `width`'s
/// value as its expression. No other parameter is made.
#[test]
fn editing_a_dimension_to_a_definition_names_its_parameter() {
    let mut h = line([25., 0.]);
    place(&mut h, &[[12.5, 0.]], [12.5, 8.]);
    type_value(&mut h, "25");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    let params = h.app.session.doc.params.len();
    let undo = h.app.session.undo.len();
    crate::dim_view::edit_param(&h.app, "d1");
    h.settle();
    type_value(&mut h, "width = 30");
    h.step(&json!({"key":"Enter"})).unwrap();
    let doc = &h.app.session.doc;
    assert!(doc.param("d1").is_none(), "{:?}", h.app.status);
    assert_eq!(doc.param("width").map(|p| p.expr.as_str()), Some("30"));
    assert_eq!(doc.params.len(), params, "renamed, not added");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert!(h.app.status.as_ref().is_some_and(|s| !s.2 && s.0.contains("`width`")), "{:?}", h.app.status);
    let sk = doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!(sk.constraints.iter().any(|c| c.param.as_deref() == Some("width") && c.kind.value().is_some_and(|v| (v - 30.0).abs() < 1e-6)));
}

/// A variable created over a dimension takes its size, whichever unit the dimension and the design
/// are in: a saved bare number is in the dimension's own unit.
#[test]
fn a_created_variable_takes_the_size_of_a_dimension_with_another_unit() {
    for (saved, unit, design, mm) in
        [("20", "in", "mm", 508.0), ("20", "in", "in", 508.0), ("12 + 8", "mm", "in", 20.0), ("12 + 8", "cm", "mm", 200.0), ("=20", "mm", "mm", 20.0)]
    {
        let mut h = line([30., 0.]);
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"30 mm"})).unwrap();
        h.app.run("document.units", json!({"units":design})).unwrap();
        h.app.run("parameters.change", json!({"name":"d1","expression":saved,"unit":unit})).unwrap();
        h.settle();
        crate::dim_view::edit_param(&h.app, "d1");
        h.settle();
        type_value(&mut h, "breite");
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"handle":"dim:create_variable"}})).unwrap();
        h.settle();
        let value = h.app.session.doc.eval("breite", solidcraft_engine::doc::expr::Kind::Length).unwrap();
        assert!((value - mm).abs() < 1e-9, "{saved} {unit} in a {design} design: {value} mm, {:?}", h.app.status);
        crate::dim_view::cancel();
    }
}

/// #18721: mistyping an unknown parameter must preserve the error. A single explicit
/// Create variable action then seeds the new parameter with the dimension's value, in
/// one undo step; cancelling instead creates nothing.
#[test]
fn dimension_create_variable_requires_an_explicit_click_after_the_error() {
    // New dimension: entering an unknown name refuses it without modifying the sketch.
    let mut h = line([25., 0.]);
    place(&mut h, &[[12.5, 0.]], [12.5, 8.]);
    let before = h.app.session.undo.len();
    type_value(&mut h, "breite");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(crate::dim_view::editing(), "unknown name must remain a correctable error");
    assert!(h.app.status.as_ref().is_some_and(|s| s.2 && s.0.contains("unknown parameter")), "{:?}", h.app.status);
    assert!(h.app.session.doc.param("breite").is_none());
    assert_eq!(h.app.session.undo.len(), before);
    h.frames(2);
    assert!(crate::scenario::rect_of("dim:create_variable").is_some(), "error offers Create variable");
    h.step(&json!({"click":{"handle":"dim:create_variable"}})).unwrap();
    h.settle();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    assert!(h.app.status.as_ref().is_some_and(|s| !s.2), "{:?}", h.app.status);
    assert_eq!(h.app.session.undo.len(), before + 1);
    let doc = &h.app.session.doc;
    assert!(doc.param("breite").is_some());
    let sk = doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!(sk.constraints.iter().any(|c| c.param.as_deref().and_then(|p| doc.param(p)).is_some_and(|p| p.expr == "breite")
        && c.kind.value().is_some_and(|v| (v - 25.0).abs() < 1e-6)));

    // Existing dimension: no implicit rename, and explicit click retains the old size.
    let mut h = line([30., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"30 mm"})).unwrap();
    h.settle();
    let before = h.app.session.undo.len();
    crate::dim_view::edit_param(&h.app, "d1");
    h.settle();
    type_value(&mut h, "breite");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(crate::dim_view::editing(), "the typo must be refused");
    assert!(h.app.session.doc.param("breite").is_none());
    assert!(h.app.session.doc.param("d1").is_some());
    assert_eq!(h.app.session.undo.len(), before);
    h.frames(2);
    assert!(crate::scenario::rect_of("dim:create_variable").is_some());
    h.step(&json!({"click":{"handle":"dim:create_variable"}})).unwrap();
    h.settle();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    assert!(h.app.session.doc.param("d1").is_none());
    assert_eq!(h.app.session.doc.param("breite").map(|p| p.expr.as_str()), Some("30 mm"));
    assert_eq!(h.app.session.undo.len(), before + 1);
    crate::dim_view::cancel();

    // A typo cancelled without clicking the fix must not add a variable or undo step.
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"20 mm"})).unwrap();
    h.settle();
    let before = h.app.session.undo.len();
    crate::dim_view::edit_param(&h.app, "d1");
    h.settle();
    type_value(&mut h, "widht");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(crate::dim_view::editing());
    assert!(h.app.session.doc.param("widht").is_none());
    h.step(&json!({"key":"Escape"})).unwrap();
    h.settle();
    assert!(h.app.session.doc.param("widht").is_none());
    assert_eq!(h.app.session.undo.len(), before);
    crate::dim_view::cancel();
}

/// The separate dimension window offers the same explicit fix after an unknown-name error.
#[test]
fn window_dimension_create_variable_is_opt_in() {
    let mut h = windowed([30., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"30 mm"})).unwrap();
    h.settle();
    let before = h.app.session.undo.len();
    crate::dim_view::edit_param(&h.app, "d1");
    h.settle();
    type_value(&mut h, "breite");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(crate::dim_view::editing());
    assert!(h.app.session.doc.param("breite").is_none());
    h.frames(2);
    assert!(crate::scenario::rect_of("dim:create_variable").is_some());
    h.step(&json!({"click":{"handle":"dim:create_variable"}})).unwrap();
    h.settle();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.param("breite").map(|p| p.expr.as_str()), Some("30 mm"));
    assert_eq!(h.app.session.undo.len(), before + 1);
    crate::dim_view::cancel();
}

/// The status line after a dimension is applied reads in the interface language (#8863): a
/// new parameter (`w = 40/2`), a plain value, a renamed parameter and a driven dimension, with
/// the parameter name kept as typed. The Dimension tool stays on, so each also asks for the next
/// picks (#22915).
#[test]
fn the_status_after_a_dimension_is_in_the_interface_language() {
    crate::i18n::install();
    let pl = solidcraft_ui_text::Locale::for_language("pl");
    let en = solidcraft_ui_text::Locale::for_language("en");
    let status = |h: &Harness| h.app.status.as_ref().map(|s| (s.0.clone(), s.2));
    let next = |applied: &str| pl.format("sketch.dimension_applied_next", &[("applied", applied)]);
    let polish = |mut h: Harness| {
        h.app.preferences.language = "pl".into();
        h.frames(2);
        h
    };
    // A new parameter.
    let mut h = polish(line([25., 0.]));
    place(&mut h, &[[12.5, 0.]], [12.5, 8.]);
    type_value(&mut h, "w = 40/2");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.session.doc.param("w").is_some(), "{:?}", h.app.status);
    assert_eq!(status(&h), Some((next("Wymiar zastosowany; zdefiniowano parametr `w`"), false)));
    // A plain value, then the same dimension renamed to `width = 30`.
    let mut h = polish(line([25., 0.]));
    place(&mut h, &[[12.5, 0.]], [12.5, 8.]);
    type_value(&mut h, "25");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(status(&h), Some((next(pl.text("sketch.dimension_applied")), false)));
    h.settle();
    crate::dim_view::edit_param(&h.app, "d1");
    h.settle();
    type_value(&mut h, "width = 30");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.session.doc.param("width").is_some(), "{:?}", h.app.status);
    assert_eq!(status(&h), Some((next(&tr!(pl, "sketch.dimension_applied_renamed", name = "width")), false)));
    // A dimension the sketch already determines is added as a driven one.
    let mut h = polish(line([20., 0.]));
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"20 mm"})).unwrap();
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    h.step(&json!({"move":{"world":[10,6,0]}})).unwrap();
    h.settle();
    h.step(&json!({"click":{"world":[10,6,0]}})).unwrap();
    assert!(!crate::dim_view::editing(), "a driven dimension has no value to edit");
    assert_eq!(status(&h), Some((pl.text("sketch.dimension_added_driven").to_string(), false)));
    for id in [
        "sketch.dimension_applied",
        "sketch.dimension_applied_defined",
        "sketch.dimension_applied_renamed",
        "sketch.dimension_applied_next",
        "sketch.dimension_added_driven",
    ] {
        assert_ne!(pl.text(id), en.text(id), "{id}: the Polish catalog translates it");
    }
    crate::dim_view::cancel();
}

/// A dimension picked on a text's letters is added as a driven one, and the status says why and
/// where the text is moved instead: Edit Text, whose position takes parameters (#22117).
#[test]
fn a_dimension_on_a_text_says_the_text_is_placed_in_edit_text() {
    crate::i18n::install();
    let en = solidcraft_ui_text::Locale::for_language("en");
    let mut h = sketch_with(&[("sketch.text", json!({"text":"I","at":[0,0],"height":10}))], [0., 5.]);
    // The longest straight edge of the letter, read from the solved sketch.
    let inspect = h.app.run("sketch.inspect", json!({})).unwrap();
    let xy = |p: &serde_json::Value| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()];
    let (a, b) = inspect["curves"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == "line" && c["link"].is_string())
        .map(|c| (xy(&c["start_at"]), xy(&c["end_at"])))
        .max_by(|(a, b), (c, d)| (b[0] - a[0]).det_hypot(b[1] - a[1]).total_cmp(&(d[0] - c[0]).det_hypot(d[1] - c[1])))
        .expect("the letter I has straight edges");
    let mid = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
    h.step(&json!({"click":{"world":[mid[0],mid[1],0]}})).unwrap();
    h.step(&json!({"move":{"world":[mid[0] - 6.,mid[1],0]}})).unwrap();
    h.settle();
    h.step(&json!({"click":{"world":[mid[0] - 6.,mid[1],0]}})).unwrap();
    assert!(!crate::dim_view::editing(), "a driven dimension has no value to edit");
    let sketch = h.app.session.active_sketch.unwrap();
    let driven = h.app.session.doc.sketch(sketch).unwrap().constraints.iter().filter(|c| c.driven).count();
    assert_eq!(driven, 1, "{:?}", h.app.status);
    assert_eq!(h.app.status.as_ref().map(|s| s.0.clone()), Some(en.text("sketch.dimension_added_driven_text").to_string()));
    crate::dim_view::cancel();
}

/// A selected curve of the sketch is not lit where the design has it while a value is typed, as
/// a selected profile is not.
#[test]
fn a_typed_value_does_not_light_a_selected_design_curve() {
    let mut h = sketch_with(&[("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}))], [20., 10.]);
    h.step(&json!({"click":{"world":[20,0,0]}})).unwrap();
    assert_live(&h);
    keys(&mut h, "60");
    let sketch = h.app.session.active_sketch.unwrap();
    let id = solved(&h).curves[0].id.clone();
    for sel in [
        solidcraft_engine::Sel::SketchCurve { id: id.clone(), sketch: None },
        solidcraft_engine::Sel::SketchCurve { id: id.clone(), sketch: Some(sketch) },
        solidcraft_engine::Sel::ExternalSketchCurve { sketch, id: id.clone() },
    ] {
        h.app.session.selection = vec![sel.clone()];
        assert!(crate::viewport::build_highlight(&h.app).overlay.is_empty(), "{sel:?}: no curve lit while the value is typed");
    }
    crate::dim_view::cancel();
    assert!(!crate::viewport::build_highlight(&h.app).overlay.is_empty(), "lit once the value is let go");
}

/// Like other constraint pick tools, the Dimension tool hides the pointer coordinate readout
/// both while picking/pointing and while typing a value.
#[test]
fn a_typed_value_hides_the_pointer_readout() {
    let mut h = sketch_with(&[("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}))], [20., 10.]);
    h.step(&json!({"move":{"world":[10,5,0]}})).unwrap();
    h.frames(1);
    assert!(crate::scenario::rect_of("viewport:readout").is_some(), "readout while picking in Dimension");
    h.step(&json!({"click":{"world":[20,0,0]}})).unwrap();
    assert_live(&h);
    keys(&mut h, "60");
    h.step(&json!({"move":{"world":[12,6,0]}})).unwrap();
    h.frames(1);
    assert!(crate::scenario::rect_of("viewport:readout").is_none(), "no readout while the value is typed");
    crate::dim_view::cancel();
}

/// A curvature comb's teeth are the design's: while a value is typed they are not drawn.
#[test]
fn a_typed_value_hides_the_curvature_combs() {
    let mut h = sketch_with(&[("sketch.circle.center", json!({"center":[20,10],"radius":5}))], [20., 10.]);
    let id = solved(&h).curves[0].id.clone();
    h.app.run("inspect.curvature_comb", json!({"curves":[id]})).unwrap();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    let teeth = egui::epaint::Stroke::new(1.0, solidcraft_theme::Tokens::get().comb_teeth);
    let comb_drawn = |h: &Harness| h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::LineSegment { stroke, .. } if *stroke == teeth));
    h.frames(1);
    assert!(comb_drawn(&h), "the comb is drawn");
    h.step(&json!({"click":{"world":[25,10,0]}})).unwrap();
    assert_live(&h);
    keys(&mut h, "8");
    h.frames(1);
    assert!(!comb_drawn(&h), "no comb of the design while the value is typed");
    crate::dim_view::cancel();
}

/// #3137: the Dimension tool takes the origin axis along the sketch's x or y as its second
/// pick: a circle's centre, or the circle itself, is then dimensioned from that axis.
#[test]
fn a_circle_centre_is_dimensioned_from_a_sketch_axis() {
    for (picks, typed, centre) in [(vec![[30., 20.], [0., 3.]], "40 mm", [40., 20.]), (vec![[30., 20.], [3., 0.]], "12 mm", [30., 12.])] {
        crate::dim_view::cancel();
        let mut h = Harness::new();
        h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[30,20],"radius":5})).unwrap();
        // Sized already, so the first dimension below measures instead of scaling the sketch (#1365).
        h.app.run("sketch.dimension", json!({"entities":["c1"],"type":"radius","value":"5 mm"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.app.cam.target = cad_values::Vec3::new(15., 10., 0.);
        h.settle();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        for p in &picks {
            h.step(&json!({"move":{"world":[p[0],p[1],0]}})).unwrap();
            h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
        }
        type_value(&mut h, typed);
        h.step(&json!({"key":"Enter"})).unwrap();
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let o = sk.point(sk.resolve_point("c1.center").unwrap()).unwrap();
        assert!((o.x - centre[0]).abs() < 1e-6 && (o.y - centre[1]).abs() < 1e-6, "{picks:?}: {o:?} {:?}", h.app.status);
    }
}

#[test]
fn create_variable_keeps_the_diameter_taper_label() {
    let mut h = line([20., 1.]);
    h.app.run("sketch.dimension", json!({"entities":["l1","x"],"value":"1:10"})).unwrap();
    h.settle();
    crate::dim_view::edit_param(&h.app, "d1");
    h.settle();
    type_value(&mut h, "slope");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"dim:create_variable"}})).unwrap();
    h.settle();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.param("slope").unwrap().expr, "atan2((1) / 2; (10))");
    assert!(h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "⌀ taper 1:10")));
}

#[test]
fn a_diameter_taper_is_drawn_and_edited_as_a_ratio() {
    let mut h = line([20., 20.]);
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    for p in [[5., 5., 0.], [3., 0., 0.]] {
        h.step(&json!({"move":{"world":p}})).unwrap();
        h.step(&json!({"click":{"world":p}})).unwrap();
    }
    h.step(&json!({"move":{"world":[15,7,0]}})).unwrap();
    keys(&mut h, "1:10");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
    assert!(h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "⌀ taper 1:10")));
    h.step(&json!({"click":{"dimension":"d1"}})).unwrap();
    h.frames(5);
    assert!(h.widget("1:10").is_some());
    type_value(&mut h, "-1:10");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert!(h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "⌀ taper -1:10")));
}

/// #3320: after a line or a line's end, the X axis is the second pick: an angle from the axis,
/// and a distance from it. The line is picked off its midpoint, which is a point pick (#4872).
#[test]
fn a_line_is_dimensioned_against_the_sketch_x_axis() {
    for (picks, typed) in [(vec![[5., 5.], [3., 0.]], "30 deg"), (vec![[20., 20.], [3., 0.]], "12 mm")] {
        crate::dim_view::cancel();
        let mut h = Harness::new();
        h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[20,20]]})).unwrap();
        // Sized already, so the first dimension below measures instead of scaling the sketch (#1365).
        h.app.run("sketch.dimension", json!({"entities":["l1"],"type":"length","value":"28.284271247461902 mm"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.app.cam.target = cad_values::Vec3::new(10., 10., 0.);
        h.settle();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        for p in &picks {
            h.step(&json!({"move":{"world":[p[0],p[1],0]}})).unwrap();
            h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
        }
        assert_eq!(h.app.tool.as_ref().unwrap().picks.last().map(String::as_str), Some("x"), "the axis is the second pick");
        type_value(&mut h, typed);
        h.step(&json!({"key":"Enter"})).unwrap();
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let (a, b) = (sk.point(sk.resolve_point("l1.start").unwrap()).unwrap(), sk.point(sk.resolve_point("l1.end").unwrap()).unwrap());
        if typed.ends_with("deg") {
            let angle = (b - a).angle().to_degrees();
            assert!((angle - 30.0).abs() < 1e-6, "the line is at 30° to x: {angle}");
        } else {
            assert!((b.y - 12.0).abs() < 1e-6, "the end is 12 from x: {b:?}");
        }
    }
}

/// #14231: while a dimension is placed its value follows the pointer, and the pointer ring,
/// drawn after it, sat on the number. The ring is left out on the value and kept elsewhere.
#[test]
fn the_pointer_ring_stays_off_the_value_being_placed() {
    let mut h = line([20., 0.]);
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    h.step(&json!({"move":{"world":[10,6,0]}})).unwrap();
    h.settle();
    let value = crate::dim_view::draft_text().expect("the value being placed is drawn");
    let pointer = h.ctx.input(|i| i.pointer.hover_pos()).expect("the pointer is over the view");
    assert!(value.contains(pointer), "the value follows the pointer: {value:?} {pointer:?}");
    let tool = h.app.tool.as_ref().expect("the Dimension tool");
    assert!(!crate::tools::pointer_ring_shown(tool, pointer), "no ring on the value");
    assert!(!crate::tools::pointer_ring_shown(tool, value.right_center() + egui::vec2(4.0, 0.0)), "nor one that would touch it");
    assert!(crate::tools::pointer_ring_shown(tool, value.right_center() + egui::vec2(20.0, 0.0)), "the ring elsewhere");
}

/// #14121: a shown dimension whose constraint fails takes the established conflict colour; a
/// satisfied shown dimension keeps the preference colour.
#[test]
fn shown_dimensions_in_a_conflict_take_the_conflict_colour() {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    // A conflict colour nothing else in a sketch uses, so the assertions cannot pass by accident.
    h.call(
        "ui.prefs",
        json!({"theme_import": {"format":"solidcraft-theme/1","name":"Conflict marker","base":"light","colors":{"sketch_conflict":"#12ab34"}}}),
    );
    h.frame();
    let conflict = solidcraft_theme::Tokens::get().sketch_conflict;
    let custom = egui::Color32::from_rgb(0x12, 0x34, 0x56);
    h.call("ui.prefs", json!({"dimension_colour":[0x12,0x34,0x56]}));
    h.frames(2);

    // `w` places a guide line; the Reach sketch ends a 12 mm line on it. Moving the guide out of
    // reach makes the Reach sketch's length dimension fail.
    h.app.run("parameters.add", json!({"name": "w", "expression": "10 mm"})).unwrap();
    let guide = h.app.run("sketch.create", json!({"plane": "XY", "name": "Guide"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points": [[10, -30], [10, 30]], "ids": ["guide"], "connect": false})).unwrap();
    h.app.run("sketch.constraint.horizontal_vertical", json!({"line": "guide", "mode": "vertical"})).unwrap();
    h.app.run("sketch.dimension", json!({"entities": ["origin", "guide.start"], "type": "horizontal", "value": "w"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let reach = h.app.run("sketch.create", json!({"plane": "XY", "name": "Reach"})).unwrap()["sketch"].as_u64().unwrap();
    let projected = h.app.run("sketch.project", json!({"refs": [{"sketch": "Guide", "curve": "guide"}]})).unwrap()["links"][0]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    let line = h.app.run("sketch.line", json!({"points": [[0, 0], [10, -(44.0_f64).sqrt()]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.dimension", json!({"entities": [line], "value": 12})).unwrap();
    h.app.run("sketch.constraint.coincident", json!({"a": format!("{line}.end"), "b": projected})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("parameters.change", json!({"name": "w", "expression": "20 mm"})).unwrap();
    h.settle();
    assert!(!crate::open_meshing::session_world(&h.app.session).sketch(reach).unwrap().report.ok(), "the conflict is real");

    for id in [guide, reach] {
        crate::browser::set_sketch_visible(&mut h.app, id, true);
        h.app.session.visibility.shown_dimensions.push(id);
    }
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 80.0;
    h.app.cam.target = cad_values::Vec3::new(10.0, 0.0, 0.0);
    h.settle();

    let failing = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let ss = st.sketch(reach).unwrap();
        ss.sketch.constraints.iter().find(|c| c.kind.is_dimension() && ss.report.failing.contains(&c.id)).map(|c| c.id.clone())
    }
    .expect("a failing dimension is shown");
    assert_eq!(model_text_shape_of(&h, reach, &failing).fallback_color, conflict, "the failing shown dimension takes the conflict colour");

    // The Guide's satisfied dimension keeps the custom preference colour.
    let satisfied = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let ss = st.sketch(guide).unwrap();
        ss.sketch.constraints.iter().find(|c| c.kind.is_dimension() && !ss.report.failing.contains(&c.id)).map(|c| c.id.clone())
    }
    .expect("a satisfied shown dimension is drawn");
    assert_eq!(model_text_shape_of(&h, guide, &satisfied).fallback_color, custom, "a satisfied shown dimension keeps the preference colour");

    // With the Sketch preference off, the failing dimension keeps its old error red.
    h.app.preferences.sketch_conflict_colour = false;
    h.settle();
    assert_eq!(model_text_shape_of(&h, reach, &failing).fallback_color, solidcraft_theme::Tokens::get().error);
    h.call("ui.prefs", json!({"theme": "dark"}));
    h.frame();
}

#[test]
fn reference_pick_and_slight_drag_outside_work_on_dimension_editor() {
    crate::dim_view::cancel();
    let mut h = sketch_with(&[("sketch.line", json!({"points":[[0,0],[40,0]]})), ("sketch.line", json!({"points":[[0,15],[20,15]]}))], [20., 7.5]);
    let p1 = h.app.run("sketch.dimension", json!({"entities":["l1"],"value":40,"text_at":[20,-6]})).unwrap()["param"].as_str().unwrap().to_string();
    let p2 = h.app.run("sketch.dimension", json!({"entities":["l2"],"value":20,"text_at":[10,22]})).unwrap()["param"].as_str().unwrap().to_string();
    h.settle();

    // Open the second dimension for editing (`live == None`) and click the first dimension's
    // label: `press_on_reference` must recognise the target after `EDIT.take()`.
    crate::dim_view::edit_param(&h.app, &p2);
    h.frames(5);
    assert!(crate::dim_view::editing(), "d2 editor should open");
    h.frames(40);
    h.step(&json!({"click":{"dimension":p1}})).unwrap();
    h.frames(40);
    assert!(crate::dim_view::editing(), "clicking another dimension inserts reference instead of closing");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    assert!(!crate::dim_view::editing());

    // Outside press followed by a slight drag release accepts the editor without passing a pick
    // through to the active Dimension tool.
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    crate::dim_view::edit_param(&h.app, &p2);
    h.frames(5);
    assert!(crate::dim_view::editing());
    type_value(&mut h, "25");
    let view = h.app.viewport.rect.unwrap();
    let proj = crate::viewport::projection(&h.app, view);
    let end = proj.to_screen(cad_values::Vec3::new(30.0, 0.0, 0.0)).unwrap();
    let start = [end.x + 12.0, end.y - 10.0];
    h.step(&json!({"drag":[start, [end.x, end.y]], "steps": 4})).unwrap();
    h.frames(2);
    assert!(!crate::dim_view::editing(), "outside press accepted on edit box");
    assert!(h.app.tool.as_ref().is_some_and(|t| t.picks.is_empty()), "slight drag release must not pick in Dimension tool");
    let d2_val = h.app.session.doc.eval(&p2, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((d2_val - 25.0).abs() < 1e-6, "expected accepted value 25, got {d2_val}");
    crate::dim_view::cancel();
}

/// After D, a pick, a value and Enter, the Dimension tool is still on and the status says so: it
/// confirms the dimension and asks for the next picks, as the tool's own hint. The confirmation
/// alone read as the tool having ended, so D (which closes a running tool) seemed to do nothing
/// (#22915). Esc then leaves the tool.
#[test]
fn after_a_dimension_is_applied_the_status_shows_the_tool_is_still_on() {
    let mut h = line([25., 0.]);
    h.step(&json!({"key":"D"})).unwrap();
    h.step(&json!({"click":{"world":[12.5,0,0]}})).unwrap();
    assert!(crate::dim_view::editing(), "a pick opens the value box");
    type_value(&mut h, "30");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!crate::dim_view::editing());
    assert!((h.app.session.doc.eval("d1", solidcraft_engine::doc::expr::Kind::Length).unwrap() - 30.).abs() < 1e-6);
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.dimension"), "the tool stays on for the next dimension");
    let applied = tr!("sketch.dimension_applied").to_string();
    let expected = solidcraft_ui_text::format("sketch.dimension_applied_next", &[("applied", &applied)]);
    assert_eq!(h.app.status.as_ref().map(|s| (s.0.clone(), s.2)), Some((expected, false)));
    assert!(h.app.status_is_tool_hint, "the status is the running tool's hint");
    h.frames(2);
    assert!(crate::scenario::rect_of("toast").is_some(), "the hint is shown while the tool takes picks");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.tool.is_none(), "Esc leaves the tool");
    crate::dim_view::cancel();
}

/// With the Show tool hints preference off, a running tool's guidance is not drawn, while the tool
/// still runs and the hint is still the status (#27902). The default keeps showing it.
#[test]
fn tool_hints_can_be_turned_off_in_preferences() {
    assert!(crate::prefs::Prefs::default().sketch_tool_hints, "the default keeps showing the hints");
    let mut h = line([25., 0.]);
    h.call("ui.prefs", json!({"sketch_tool_hints": false}));
    assert!(!h.app.preferences.sketch_tool_hints);
    h.step(&json!({"key":"D"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.dimension"), "the tool runs");
    assert!(h.app.status_is_tool_hint, "its hint is still the status");
    assert!(crate::scenario::rect_of("toast").is_none(), "the hint is not drawn");
    // The confirmation of a dimension still shows: only the next-step guidance is a hint.
    h.step(&json!({"click":{"world":[12.5,0,0]}})).unwrap();
    type_value(&mut h, "30");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.status.as_ref().map(|s| (s.0.clone(), s.2)), Some((tr!("sketch.dimension_applied").to_string(), false)));
    assert!(!h.app.status_is_tool_hint, "the confirmation is an ordinary status");
    assert!(crate::scenario::rect_of("toast").is_some(), "the confirmation is drawn");
    h.step(&json!({"key":"Escape"})).unwrap();
    crate::dim_view::cancel();
}

/// A 20 mm line near the top of the drawable area: room below its dimension's text whatever
/// panels dock around the view.
fn roomy_line() -> Harness {
    let mut h = line([20., 0.]);
    h.call("ui.resize", json!({"width": 1400.0, "height": 1100.0}));
    h.settle();
    near_top(&mut h, 0.0);
    h
}

/// Pans the view so world `y` sits just below the top of the drawable area.
fn near_top(h: &mut Harness, y: f64) {
    let top = h.app.viewport.layout.as_ref().map(|l| l.drawable).or(h.app.viewport.rect).expect("a view").top();
    let (at, up) = (screen(h, [0., y]), screen(h, [0., y + 1.]));
    h.app.cam.target.y += (at.y - (top + 60.0)) as f64 / (up.y - at.y) as f64;
    h.settle();
}

fn box_rect(h: &Harness) -> egui::Rect {
    h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_dim_edit_area"))).expect("the value box is drawn")
}

fn screen(h: &mut Harness, world: [f64; 2]) -> egui::Pos2 {
    let p = h.call("ui.worldToScreen", json!({"points": [[world[0], world[1], 0]]}))["result"][0].clone();
    egui::pos2(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32)
}

/// A placed dimension's box opens beside its text, clear of the line. Its name line drags it
/// while the value keeps the keyboard; the next box opens beside its own text.
#[test]
fn a_placed_dimension_box_opens_beside_its_text_and_keeps_where_it_was_dragged() {
    let mut h = roomy_line();
    place(&mut h, &[[10., 0.]], [10., -6.]);
    h.frames(3);
    let text = screen(&mut h, [10., -6.]);
    let (a, b) = (screen(&mut h, [0., 0.]), screen(&mut h, [20., 0.]));
    let first = box_rect(&h);
    assert!(!first.expand(2.0).contains(text), "the box is beside its text, not over it: {first:?} {text:?}");
    let line_band = egui::Rect::from_two_pos(a, b).expand(2.0);
    assert!(!first.intersects(line_band), "the box is clear of the measured line: {first:?} {line_band:?}");
    let name = h.app.session.doc.next_d_name();
    let grip = h.widget(&format!("Dimension: {name}")).expect("the box's name line");
    h.step(&json!({"drag": [grip, [grip[0] + 60.0, grip[1] + 40.0]], "steps": 8})).unwrap();
    h.frames(3);
    assert!(crate::dim_view::editing(), "dragging the box keeps it open");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")), "the value keeps the keyboard");
    let dragged = box_rect(&h);
    let by = dragged.min - first.min;
    assert!((by - egui::vec2(60.0, 40.0)).length() < 2.0, "moved with the pointer: {by:?}");
    assert!((crate::dim_view::moved(&h.ctx) - egui::vec2(60.0, 40.0)).length() < 2.0);
    type_value(&mut h, "12");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.doc.param(&name).unwrap().expr, "12", "the value typed after the drag applies");
    // The next box opens beside its own text, as the first did before it was dragged.
    h.frames(40);
    h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    h.settle();
    near_top(&mut h, -10.);
    place(&mut h, &[[6., -10.]], [6., -14.]);
    h.frames(3);
    let next = box_rect(&h).min - screen(&mut h, [6., -14.]);
    let was = first.min - text;
    assert!((next - was).length() < 3.0, "opens beside its text, not where the last was dropped: {next:?} vs {was:?}");
}

/// The dimension window's name line drags it too; a new window opens beside its own dimension.
#[test]
fn the_dimension_window_drags_by_its_name_and_remembers_it() {
    let mut h = roomy_line();
    h.app.preferences.dimension_input = crate::prefs::DimensionInput::Window;
    place(&mut h, &[[10., 0.]], [10., -6.]);
    h.frames(3);
    let area = || egui::Id::unique("sc_dim_window");
    let first = h.ctx.memory(|m| m.area_rect(area())).expect("the window is drawn");
    let name = h.app.session.doc.next_d_name();
    let grip = h.widget(&format!("Dimension: {name}")).expect("the window's name line");
    h.step(&json!({"drag": [grip, [grip[0] - 50.0, grip[1] + 30.0]], "steps": 8})).unwrap();
    h.frames(3);
    assert!(crate::dim_view::editing(), "dragging the window keeps it open");
    let by = h.ctx.memory(|m| m.area_rect(area())).unwrap().min - first.min;
    assert!((by - egui::vec2(-50.0, 30.0)).length() < 2.0, "moved with the pointer: {by:?}");
    assert!((crate::dim_view::moved(&h.ctx) - egui::vec2(-50.0, 30.0)).length() < 2.0);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    assert!(!crate::dim_view::editing());
    assert_eq!(crate::dim_view::moved(&h.ctx), egui::Vec2::ZERO, "closed: the next window opens beside its dimension");
}

/// One frame in which `key` is pressed, with no frame of its own before or after it.
fn press(h: &mut Harness, key: egui::Key) {
    h.frame_with(vec![egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
}

/// Where the value box or window `area` opens on dimension `name` when nothing was dragged:
/// opened after a few frames with none.
fn fresh_editor(h: &mut Harness, name: &str, area: egui::Id) -> egui::Rect {
    crate::dim_view::cancel();
    h.frames(5);
    crate::dim_view::edit_param(&h.app, name);
    h.frames(3);
    h.ctx.memory(|m| m.area_rect(area)).expect("the editor is drawn")
}

/// #22388: a dragged dimension value box, or window, keeps its place only while it is open. Applied
/// with Enter and followed on the very next frame by the next one, the next opens beside its own
/// dimension, not where the last was dropped.
#[test]
fn a_dragged_dimension_editor_is_forgotten_when_the_next_opens_on_the_next_frame() {
    for window in [false, true] {
        let mut h = roomy_line();
        if window {
            h.app.preferences.dimension_input = crate::prefs::DimensionInput::Window;
        }
        let area = egui::Id::unique(if window { "sc_dim_window" } else { "sc_dim_edit_area" });
        place(&mut h, &[[10., 0.]], [10., -6.]);
        h.frames(3);
        let first = h.ctx.memory(|m| m.area_rect(area)).expect("the editor is drawn");
        let name = h.app.session.doc.next_d_name();
        let grip = h.widget(&format!("Dimension: {name}")).expect("the editor's name line");
        h.step(&json!({"drag": [grip, [grip[0] + 60.0, grip[1] + 40.0]], "steps": 8})).unwrap();
        h.frames(3);
        let by = h.ctx.memory(|m| m.area_rect(area)).unwrap().min - first.min;
        assert!((by - egui::vec2(60.0, 40.0)).length() < 2.0, "window {window}: dragged: {by:?}");
        type_value(&mut h, "12");
        press(&mut h, egui::Key::Enter);
        assert!(!crate::dim_view::editing(), "window {window}: Enter applies");
        assert_eq!(h.app.session.doc.param(&name).unwrap().expr, "12");
        // The next editor opens on the very next frame.
        crate::dim_view::edit_param(&h.app, &name);
        h.frames(3);
        assert!(crate::dim_view::editing(), "window {window}: the next editor opens");
        let next = h.ctx.memory(|m| m.area_rect(area)).expect("the next editor is drawn");
        let own = fresh_editor(&mut h, &name, area);
        assert!((next.min - own.min).length() < 1.0, "window {window}: opens beside its dimension {own:?}, not where the last was dropped: {next:?}");
        crate::dim_view::cancel();
    }
}

/// A sketch on XY with `l1` at the bottom, `l2` left, `l3` right and `l4` slanted on top, drawn
/// last. The Dimension tool starts and each of `picks` is clicked; with `undo`, the Undo button
/// (it runs `edit.undo` and leaves the tool on) then takes `l4` away.
fn dimension_picked_then_undone(picks: &[[f64; 2]], undo: bool) -> Harness {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-10,0],[70,0]]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,-10],[0,70]]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[60,-10],[60,70]]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-10,60],[70,70]]})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    for p in picks {
        h.step(&json!({"click":{"world":[p[0],p[1],0]}})).unwrap();
    }
    if undo {
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        let sid = h.app.session.active_sketch.unwrap();
        assert!(h.app.session.model.state().sketch(sid).unwrap().sketch.curve_index("l4").is_none(), "Undo took l4");
    }
    h
}

/// The dimensions of the active sketch, as the constraint each one is.
fn sketch_dimensions(h: &Harness) -> Vec<solidcraft_engine::sketch::ConstraintKind> {
    let sid = h.app.session.active_sketch.unwrap();
    h.app.session.model.state().sketch(sid).unwrap().sketch.constraints.iter().filter(|c| c.param.is_some()).map(|c| c.kind.clone()).collect()
}

/// Click `l2`, type 25 into the value box it opens and press Enter.
fn dimension_l2_by_clicks(h: &mut Harness) {
    h.step(&json!({"click":{"world":[0, 20, 0]}})).unwrap();
    h.step(&json!({"move":{"world":[8, 25, 0]}})).unwrap();
    keys(h, "25");
    h.step(&json!({"key":"Enter"})).unwrap();
}

/// The Dimension tool picked `l4` and the Undo button took it away (#23903): the lost pick is
/// dropped, so a click on `l2`, a typed value and Enter make one length dimension on `l2` and say
/// nothing wrong, as the same steps do without the Undo. The lost line's middle, picked
/// as `mid:l4`, goes the same way.
#[test]
fn a_dimension_whose_pick_lost_its_line_to_undo_takes_the_next_line() {
    use solidcraft_engine::sketch::ConstraintKind;
    let mut failed = Vec::new();
    for (case, picks, undo) in
        [("control", &[][..], false), ("l4 picked", &[[10., 62.5]][..], true), ("middle of l4 picked", &[[30., 65.]][..], true)]
    {
        let mut h = dimension_picked_then_undone(picks, undo);
        if undo && h.app.tool.as_ref().is_none_or(|t| !t.picks.is_empty() || !t.point_picks.is_empty()) {
            failed.push(format!("{case}: picks left {:?}", h.app.tool.as_ref().map(|t| (&t.picks, &t.point_picks))));
        }
        if undo && crate::dim_view::live().is_some() {
            failed.push(format!("{case}: the value box for the lost pick is still open"));
        }
        dimension_l2_by_clicks(&mut h);
        let error = h.app.status.as_ref().filter(|s| s.2).map(|s| s.0.clone());
        let dims = sketch_dimensions(&h);
        let sid = h.app.session.active_sketch.unwrap();
        let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
        let on_l2 = matches!(dims.as_slice(), [ConstraintKind::Length { l, .. }] if sk.curves[*l].id == "l2");
        if error.is_some() || !on_l2 {
            failed.push(format!("{case}: {dims:?}, {error:?}"));
        }
        crate::dim_view::cancel();
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A pick that stands is kept when the Undo button takes another line away: `l1` picked at its
/// middle stays `mid:l1`, so `l2` picked next measures the distance from that middle to `l2`.
#[test]
fn a_dimension_keeps_a_midpoint_pick_whose_line_stands_after_undo() {
    use solidcraft_engine::sketch::ConstraintKind;
    let mut h = dimension_picked_then_undone(&[[30., 0.]], true);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.picks.clone(), t.point_picks.clone())), Some((vec!["l1".to_string()], vec![json!("mid:l1")])));
    h.step(&json!({"click":{"world":[0, 20, 0]}})).unwrap();
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.clone()), Some(vec!["mid:l1".to_string(), "l2".to_string()]));
    let (_, c, sk) = crate::dim_view::draft_preview().expect("the middle and l2 make a dimension");
    let ConstraintKind::PointLineDistance { l, .. } = c.kind else { panic!("middle to line is a distance: {:?}", c.kind) };
    assert_eq!(sk.curves[l].id, "l2");
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
    crate::dim_view::cancel();
}

/// After the Undo button took the Dimension tool's only pick away, Esc ends the tool, as it does
/// with a pick that stands.
#[test]
fn a_dimension_whose_pick_lost_its_line_to_undo_ends_on_esc() {
    let mut h = dimension_picked_then_undone(&[[10., 62.5]], true);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.tool.is_none(), "Esc ends the tool");
    crate::dim_view::cancel();
}

/// `l1` picked at its middle and then `l4`, so the picks are the middle of `l1` and `l4`. The Undo
/// button takes `l4` away: the pick left is `l1` with its middle snapped, as a first click on that
/// middle leaves it, so placing the dimension measures the length of `l1`.
#[test]
fn a_dimension_whose_second_pick_lost_its_line_to_undo_measures_the_first_line() {
    use solidcraft_engine::sketch::ConstraintKind;
    let mut h = dimension_picked_then_undone(&[[30., 0.], [10., 62.5]], false);
    let picked = |h: &Harness| h.app.tool.as_ref().map(|t| (t.picks.clone(), t.point_picks.clone()));
    assert_eq!(picked(&h), Some((vec!["mid:l1".to_string(), "l4".to_string()], vec![json!("mid:l1")])));
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert_eq!(picked(&h), Some((vec!["l1".to_string()], vec![json!("mid:l1")])), "as a first click on the middle of l1 leaves it");
    h.step(&json!({"click":{"world":[30, 30, 0]}})).unwrap();
    assert!(crate::dim_view::editing(), "placing opens an editor: {:?}", h.app.status);
    type_value(&mut h, "25");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
    let dims = sketch_dimensions(&h);
    assert!(matches!(dims.as_slice(), [ConstraintKind::Length { l, .. }] if sk.curves[*l].id == "l1"), "{dims:?}");
    crate::dim_view::cancel();
}

/// #25276: hovering a sketch dimension shows its parameter's name and expression beside it, and
/// moving off it hides the tip.
#[test]
fn hovering_a_dimension_names_its_parameter() {
    let mut h = line([20., 0.]);
    h.app.run("parameters.add", json!({"name":"width","expression":"20","unit":"mm"})).unwrap();
    let r = h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"width","text_at":[10,8]})).unwrap();
    let param = r["param"].as_str().expect("the dimension's parameter").to_owned();
    let id = r["created"]["dimensions"][0].as_str().expect("the dimension's id").to_owned();
    h.settle();
    h.step(&json!({"move":{"dimension":id}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::hover_tip().as_deref(), Some(format!("Parameter {param} = width").as_str()));
    assert!(crate::scenario::rect_of("sketch:dimension_tip").is_some(), "the tip is drawn");
    h.step(&json!({"move":{"world":[0,-30,0]}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::hover_tip(), None, "off the dimension the tip is gone");
}

/// #29314: a named driven dimension shows its name on hover as a driving one does, with what it
/// measures; an unnamed one shows no tip.
#[test]
fn hovering_a_named_driven_dimension_names_it() {
    let mut h = line([20., 0.]);
    let r = h.app.run("sketch.dimension", json!({"entities":["l1"],"driven":true,"text_at":[10,8]})).unwrap();
    let id = r["created"]["dimensions"][0].as_str().expect("the dimension's id").to_owned();
    h.settle();
    h.step(&json!({"move":{"dimension":id}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::hover_tip(), None, "an unnamed driven dimension has no name to show");
    h.app.run("sketch.toggle_driven", json!({"constraint": id, "driven": true, "name": "span"})).unwrap();
    h.settle();
    h.step(&json!({"move":{"world":[0,-30,0]}})).unwrap();
    h.step(&json!({"move":{"dimension":id}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::hover_tip().as_deref(), Some("Parameter span = 20 mm"));
    assert!(crate::scenario::rect_of("sketch:dimension_tip").is_some(), "the tip is drawn");
}

/// A real right-click on the view at `at` (sketch coordinates), through the same input path a
/// mouse takes, and the rows of the menu it opened as `ui.menu` reports them: (id, label).
fn right_click_menu(h: &mut Harness, at: [f64; 2]) -> Vec<(String, String)> {
    h.step(&json!({"click": {"sketch": at}, "button": "right"})).unwrap();
    h.frames(2);
    let menu = h.call("ui.menu", json!({}));
    assert_eq!(menu["result"]["open"], json!(true), "a right-click on the view opens its menu: {menu}");
    menu["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["id"].as_str().unwrap_or_default().to_owned(), i["label"].as_str().unwrap_or_default().to_owned()))
        .collect()
}

/// Click a row of the open menu where it is drawn, as a person does.
fn click_menu_row(h: &mut Harness, id: &str) {
    let r = crate::scenario::rect_of(&format!("menu:{id}")).unwrap_or_else(|| panic!("the menu row {id} is not drawn"));
    h.step(&json!({"click": [r.center().x, r.center().y]})).unwrap();
    h.frames(2);
}

fn menu_open(h: &mut Harness) -> bool {
    h.call("ui.menu", json!({}))["result"]["open"] == json!(true)
}

/// #29334: placing a dimension from a line to a parallel construction line, the half of a
/// revolve profile, the menu offers Switch to Diameter as it does for a circle; the row places a
/// diameter about that line. It starts as a distance, as it did ("Changes a default: no"), and a
/// line across the reference gets no row.
#[test]
fn a_line_to_construction_line_dimension_switches_to_a_diameter_while_placed() {
    use solidcraft_engine::sketch::ConstraintKind;
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[15, 0], [15, 30]], "ids": ["side"]})).unwrap();
    h.app.run("sketch.line", json!({"points": [[-10, -5], [-10, 35]], "ids": ["axis"]})).unwrap();
    h.app.run("sketch.construction", json!({"curves": ["axis"]})).unwrap();
    h.app.run("sketch.line", json!({"points": [[25, 0], [45, 20]], "ids": ["slant"]})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 120.0;
    h.app.cam.target = cad_values::Vec3::new(15.0, 15.0, 0.0);
    h.settle();

    // A line across the reference: an angle, no switch.
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    h.step(&json!({"click": {"sketch": [30, 5]}})).unwrap();
    h.step(&json!({"click": {"sketch": [-10, 25]}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::placing_radial(&h.app), None, "a slanted line has no diameter about the axis");
    crate::dim_view::cancel();
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);

    // The parallel side: a distance first, then the menu's row makes it a diameter.
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    h.step(&json!({"click": {"sketch": [15, 22]}})).unwrap();
    h.step(&json!({"click": {"sketch": [-10, 8]}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(false), "it starts as a distance: {:?}", h.app.tool.as_ref().map(|t| &t.picks));
    let menu = right_click_menu(&mut h, [8.0, 40.0]);
    assert_eq!(menu[0], ("ui.togglePlacementDiameter".to_owned(), "Switch to Diameter".to_owned()), "{menu:?}");
    click_menu_row(&mut h, "ui.togglePlacementDiameter");
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(true));
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(
        matches!(sketch_dimensions(&h).last(), Some(ConstraintKind::LinearDiameter { value, .. }) if (*value - 50.0).abs() < 1e-6),
        "{:?}",
        sketch_dimensions(&h)
    );
    crate::dim_view::cancel();
}

/// #26227, #26649: while placing a dimension on a circle or arc, a right-click on the view opens
/// the sketch's usual menu with Switch to Radius / Diameter as one row at its top (it never
/// replaces the menu), clicking that row switches the dimension being placed, and Esc closes only
/// the menu. The next circle or arc still starts from its default.
#[test]
fn radial_dimension_placement_switches_between_radius_and_diameter_and_preserves_defaults() {
    use solidcraft_engine::sketch::ConstraintKind;
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [35, 0], "radius": 8})).unwrap();
    h.app.run("sketch.arc.center_point", json!({"center": [0, -30], "start": [10, -30], "end": [0, -20]})).unwrap();
    h.app.run("sketch.arc.center_point", json!({"center": [35, -30], "start": [43, -30], "end": [35, -22]})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 120.0;
    h.app.cam.target = cad_values::Vec3::new(15.0, -15.0, 0.0);
    h.settle();

    // First circle: defaults to Diameter ("Ø").
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    h.step(&json!({"click": {"sketch": [10, 0]}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(true));
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("⌀"));
    assert!(crate::scenario::rect_of("dim:radial_prefix").is_some());

    // A right-click on empty space: the sketch's whole menu, the switch its first row.
    let menu = right_click_menu(&mut h, [17.0, 15.0]);
    assert_eq!(menu[0], ("ui.togglePlacementDiameter".to_owned(), "Switch to Radius".to_owned()), "{menu:?}");
    for id in ["sketch.trim", "ui.finishSketch", "ui.cancelSketch", "edit.undo"] {
        assert!(menu.iter().any(|(i, _)| i == id), "the sketch's menu keeps {id}: {menu:?}");
    }
    assert_eq!(menu.iter().filter(|(i, _)| i == "ui.togglePlacementDiameter").count(), 1, "{menu:?}");
    // Clicking the row switches the dimension being placed, which stays placed.
    click_menu_row(&mut h, "ui.togglePlacementDiameter");
    assert!(!menu_open(&mut h));
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(false));
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("R"));

    // Esc with the menu open closes the menu, not the dimension being placed.
    let menu = right_click_menu(&mut h, [17.0, 15.0]);
    assert_eq!(menu[0].1, "Switch to Diameter");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!menu_open(&mut h));
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(false), "Esc on the menu keeps the placement");
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("R"));

    // And back to Diameter ("Ø") from the menu.
    right_click_menu(&mut h, [17.0, 15.0]);
    click_menu_row(&mut h, "ui.togglePlacementDiameter");
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(true));
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("⌀"));

    // `sketch.toggle_diameter` switches to Radius ("R") then Enter commits it.
    h.app.start("sketch.toggle_diameter");
    h.frames(2);
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(false));
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(matches!(sketch_dimensions(&h).last(), Some(ConstraintKind::Radius { value, .. }) if (*value - 10.0).abs() < 1e-6));

    // Second circle STILL defaults to Diameter ("Changes a default: no").
    h.step(&json!({"click": {"sketch": [43, 0]}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(true));
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("⌀"));
    // Its menu closed with Esc, the value box takes the keyboard back: a typed value goes in.
    right_click_menu(&mut h, [17.0, 15.0]);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!menu_open(&mut h));
    h.step(&json!({"text": "18"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(
        matches!(sketch_dimensions(&h).last(), Some(ConstraintKind::Diameter { value, .. }) if (*value - 18.0).abs() < 1e-6),
        "{:?}",
        sketch_dimensions(&h)
    );

    // First arc: defaults to Radius ("R"), `sketch.toggle_diameter` switches to Diameter ("Ø") and places Diameter.
    h.step(&json!({"click": {"sketch": [7.071, -22.929]}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(false));
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("R"));
    h.app.start("sketch.toggle_diameter");
    h.frames(2);
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(true));
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("⌀"));
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(matches!(sketch_dimensions(&h).last(), Some(ConstraintKind::Diameter { value, .. }) if (*value - 20.0).abs() < 1e-6));

    // Second arc STILL defaults to Radius ("Changes a default: no").
    h.step(&json!({"click": {"sketch": [40.657, -24.343]}})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(false));
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("R"));
    // Tab keeps its job (the value box hands the keyboard back to placing) and switches nothing.
    h.step(&json!({"key": "Tab"})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::placing_radial(&h.app), Some(false));
    crate::dim_view::cancel();

    // Out of the tool, a right-click on a circle with one radial dimension: the sketch's menu
    // offers Toggle Radius / Diameter for it, and its row switches the dimension.
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.tool.is_none());
    let first = sketch_dimensions(&h).len();
    assert!(sketch_dimensions(&h).iter().any(|k| matches!(k, ConstraintKind::Radius { value, .. } if (*value - 10.0).abs() < 1e-6)));
    let menu = right_click_menu(&mut h, [-7.071, -7.071]);
    assert!(menu.iter().any(|(i, _)| i == "sketch.toggle_diameter"), "{menu:?}");
    assert!(menu.iter().any(|(i, _)| i == "ui.finishSketch"), "the whole menu: {menu:?}");
    assert!(!menu.iter().any(|(i, _)| i == "ui.togglePlacementDiameter"), "nothing is being placed: {menu:?}");
    click_menu_row(&mut h, "sketch.toggle_diameter");
    h.settle();
    assert_eq!(sketch_dimensions(&h).len(), first);
    let diameters_20 = |h: &Harness| {
        sketch_dimensions(h).iter().filter(|k| matches!(k, ConstraintKind::Diameter { value, .. } if (*value - 20.0).abs() < 1e-6)).count()
    };
    assert!(!sketch_dimensions(&h).iter().any(|k| matches!(k, ConstraintKind::Radius { .. })), "{:?}", sketch_dimensions(&h));
    assert_eq!(diameters_20(&h), 2, "the first circle's Radius 10 became Diameter 20 beside the arc's: {:?}", sketch_dimensions(&h));
}

/// #26227: editing an existing Radius or Diameter dimension displays an unmistakable `R` or `Ø`
/// indicator in both the inline box and the floating dimension window, while lengths omit it.
#[test]
fn editing_radial_dimension_shows_r_or_diameter_prefix_in_inline_and_window_editors() {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let c = h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    let l = h.app.run("sketch.line", json!({"points": [[25, 0], [45, 0]], "infer": false})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    let cd = h.app.run("sketch.dimension", json!({"entities": [c], "text_at": [0, 15]})).unwrap();
    let dia_cid = cd["created"]["dimensions"][0].as_str().unwrap().to_owned();
    let len_cid =
        h.app.run("sketch.dimension", json!({"entities": [l], "text_at": [35, 6]})).unwrap()["created"]["dimensions"][0].as_str().unwrap().to_owned();
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 90.0;
    h.app.cam.target = cad_values::Vec3::new(15.0, 5.0, 0.0);
    h.settle();

    // Inline editor: Diameter -> "Ø", toggled to Radius -> "R", Length -> None.
    let at_dia = crate::dim_view::text_at(&dia_cid).unwrap();
    h.step(&json!({"click": [at_dia.x, at_dia.y], "double": true})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("⌀"));
    assert!(crate::scenario::rect_of("dim:radial_prefix").is_some());
    h.step(&json!({"key": "Escape"})).unwrap();

    h.app.run("sketch.toggle_diameter", json!({"constraint": dia_cid})).unwrap();
    h.settle();
    let at_rad = crate::dim_view::text_at(&dia_cid).unwrap();
    h.step(&json!({"click": [at_rad.x, at_rad.y], "double": true})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("R"));
    assert!(crate::scenario::rect_of("dim:radial_prefix").is_some());

    // Floating dimension window also renders `dimwin:radial_prefix`.
    h.step(&json!({"key": "Escape"})).unwrap();
    h.app.preferences.dimension_input = crate::prefs::DimensionInput::Window;
    h.frames(40);
    h.step(&json!({"click": [at_rad.x, at_rad.y], "double": true})).unwrap();
    h.frames(3);
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), Some("R"));
    assert!(crate::scenario::rect_of("dimwin:radial_prefix").is_some());
    h.step(&json!({"key": "Escape"})).unwrap();

    h.app.preferences.dimension_input = crate::prefs::DimensionInput::View;
    h.frames(40);
    let at_len = crate::dim_view::text_at(&len_cid).unwrap();
    h.step(&json!({"click": [at_len.x, at_len.y], "double": true})).unwrap();
    h.frames(2);
    assert_eq!(crate::dim_view::current_radial_prefix(&h.app), None);
    crate::dim_view::cancel();
}

/// Chooses a Dimension orientation in the Sketch Palette's Dimension row: opens its dropdown and
/// picks the choice (`auto`, `aligned`, `horizontal` or `vertical`).
fn choose_orientation(h: &mut Harness, choice: &str) {
    h.step(&json!({"click": {"handle": "sketch_palette:dim_orientation"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": format!("sketch_palette:dim_orientation:{choice}")}})).unwrap();
    h.frames(2);
}

/// #26398: the Dimension tool's orientation is one Sketch Palette row, a kit dropdown labelled
/// Dimension after the Line Type and display rows (never first), shown while it places a linear
/// dimension and hidden for angles and circles; no chip for it is drawn in the viewport.
#[test]
fn orientation_is_a_palette_dropdown_for_linear_targets_and_never_a_viewport_chip() {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [30, 20]], "infer": false, "connect": false})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [20, 0]], "infer": false, "connect": false})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [60, 0], "radius": 8})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 120.0;
    h.app.cam.target = cad_values::Vec3::new(30.0, 10.0, 0.0);
    h.settle();
    let no_viewport_chip = |h: &Harness| {
        h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_dim_orientation_chip"))).is_none()
            && crate::scenario::rect_of("dim_orientation:chip").is_none()
            && crate::scenario::handle_at("dim_orientation:auto").is_none()
    };

    // Outside the Dimension tool: no orientation row.
    assert!(crate::scenario::handle_at("sketch_palette:dim_orientation").is_none());

    // Starting Sketch Dimension shows the Dimension row in the Sketch Palette, and nothing in the
    // viewport.
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    h.frames(2);
    assert!(crate::scenario::handle_at("sketch_palette:dim_orientation").is_some(), "orientation row is in the Sketch Palette");
    assert!(crate::scenario::rect_of("dialog:widget:Dimension").is_some(), "the row is labelled Dimension");
    // It comes after the palette's Line Type and display rows, not first.
    let row = crate::scenario::rect_of("sketch_palette:dim_orientation").expect("orientation row");
    let line_type = crate::scenario::rect_of("dialog:caption:Line Type").expect("palette's Line Type caption");
    let snap = crate::scenario::rect_of("sketch_palette:toggle:snap").expect("palette's Snap row");
    assert!(row.top() > line_type.bottom() && row.top() >= snap.bottom(), "row {row:?} must come after Line Type {line_type:?} and Snap {snap:?}");
    assert!(no_viewport_chip(&h), "no orientation chip in the viewport");
    // Its dropdown lists every choice by its whole name.
    h.step(&json!({"click": {"handle": "sketch_palette:dim_orientation"}})).unwrap();
    h.frames(2);
    for choice in ["auto", "aligned", "horizontal", "vertical"] {
        assert!(crate::scenario::handle_at(&format!("sketch_palette:dim_orientation:{choice}")).is_some(), "{choice} in the list");
    }
    h.step(&json!({"click": {"handle": "sketch_palette:dim_orientation"}})).unwrap();
    h.frames(2);
    assert!(crate::scenario::handle_at("sketch_palette:dim_orientation:vertical").is_none(), "a second click closes the list");

    // Picking one line (off its midpoint so a second line forms an angle, not a midpoint pair)
    // keeps the row.
    h.step(&json!({"click": {"sketch": [9.0, 6.0]}})).unwrap();
    h.frames(2);
    assert!(crate::scenario::handle_at("sketch_palette:dim_orientation").is_some(), "row stays on a line");
    assert!(no_viewport_chip(&h), "no orientation chip in the viewport on a line");

    // Picking a second line (angle) hides the row.
    h.step(&json!({"click": {"sketch": [14.0, 0.0]}})).unwrap();
    h.frames(2);
    assert!(crate::scenario::handle_at("sketch_palette:dim_orientation").is_none(), "row hides on an angular dimension");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.step(&json!({"key": "Escape"})).unwrap();

    // Picking a circle hides the row.
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    h.step(&json!({"click": {"sketch": [68.0, 0.0]}})).unwrap();
    h.frames(2);
    assert!(crate::scenario::handle_at("sketch_palette:dim_orientation").is_none(), "row hides on a circle");
    assert!(no_viewport_chip(&h));
    // With a line's end picked too, the dimension runs from that point to the circle's edge: the
    // row is back, and Horizontal measures along x, 68 − 30 = 38 to the clicked far edge.
    h.step(&json!({"click": {"sketch": [30.0, 20.0]}})).unwrap();
    h.frames(2);
    assert!(crate::scenario::handle_at("sketch_palette:dim_orientation").is_some(), "row shows for a point and a circle");
    choose_orientation(&mut h, "horizontal");
    let kind = crate::dim_view::draft_preview().map(|(_, c, _)| c.kind);
    assert!(
        matches!(kind, Some(solidcraft_engine::sketch::ConstraintKind::PointCircleDistance { value, far: true, .. }) if (value - 38.0).abs() < 1e-5),
        "{kind:?}"
    );
    h.step(&json!({"key": "Escape"})).unwrap();
    h.step(&json!({"key": "Escape"})).unwrap();
    crate::dim_view::cancel();
}

/// #26398: the Dimension tool starts in Auto (preserving cursor-driven inference), keeps a chosen
/// orientation across consecutive dimensions during the same tool run, and starts back at Auto
/// when the tool is started again.
#[test]
fn dimension_orientation_starts_auto_persists_in_tool_run_and_resets_on_restart() {
    use crate::dim_view::DimensionOrientation;
    use solidcraft_engine::sketch::ConstraintKind;
    crate::dim_view::cancel();
    let mut h = line([30.0, 40.0]);
    h.app.home.open = false;
    h.app.cam.distance = 240.0;
    h.app.cam.target = cad_values::Vec3::new(35.0, 25.0, 0.0);
    h.settle();

    // Starting Sketch Dimension begins in Auto; placing text above the line infers Horizontal.
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().dimension_orientation, DimensionOrientation::Auto);
    h.frames(2);
    h.step(&json!({"click": {"sketch": [15.0, 20.0]}})).unwrap();
    h.step(&json!({"move": {"sketch": [15.0, 65.0]}})).unwrap();
    h.settle();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(
        matches!(sketch_dimensions(&h).as_slice(), [ConstraintKind::DistanceX { value, .. }] if (*value - 30.0).abs() < 1e-6),
        "default Auto still infers Horizontal when placed above: {:?}",
        sketch_dimensions(&h)
    );

    // Choose Horizontal explicitly in the Sketch Palette, place a dimension on a second line, and verify the
    // tool keeps Horizontal for the next dimension in the same run (even when moving the pointer
    // to the side where Auto would infer Vertical).
    h.app.run("sketch.line", json!({"points": [[25, 0], [55, 40]], "infer": false, "connect": false})).unwrap();
    h.app.run("sketch.line", json!({"points": [[55, 0], [85, 40]], "infer": false, "connect": false})).unwrap();
    h.settle();
    h.frames(2);
    choose_orientation(&mut h, "horizontal");
    assert_eq!(h.app.tool.as_ref().unwrap().dimension_orientation, DimensionOrientation::Horizontal);
    h.step(&json!({"click": {"sketch": [40.0, 20.0]}})).unwrap();
    h.step(&json!({"move": {"sketch": [40.0, 65.0]}})).unwrap();
    h.settle();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert_eq!(
        h.app.tool.as_ref().unwrap().dimension_orientation,
        DimensionOrientation::Horizontal,
        "orientation stays Horizontal for the rest of the Dimension tool run"
    );

    h.step(&json!({"click": {"sketch": [70.0, 20.0]}})).unwrap();
    h.step(&json!({"move": {"sketch": [95.0, 20.0]}})).unwrap();
    h.settle();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert_eq!(h.app.tool.as_ref().unwrap().dimension_orientation, DimensionOrientation::Horizontal);
    assert!(
        matches!(sketch_dimensions(&h).last(), Some(ConstraintKind::DistanceX { value, .. }) if (*value - 30.0).abs() < 1e-6),
        "persisted Horizontal still forces DistanceX on the next dimension: {:?}",
        sketch_dimensions(&h)
    );

    // Exiting the Dimension tool and starting it again starts back at Auto.
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.tool.is_none(), "Escape exits the Dimension tool");
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().dimension_orientation, DimensionOrientation::Auto, "restarting the Dimension tool begins in Auto");
    h.step(&json!({"key": "Escape"})).unwrap();
    crate::dim_view::cancel();
}

/// #26398: choosing Aligned, Horizontal, or Vertical in the Sketch Palette overrides
/// cursor placement for both lines and two points, including while the live editor is open.
#[test]
fn choosing_aligned_horizontal_or_vertical_before_placing_overrides_cursor_inference() {
    use solidcraft_engine::sketch::ConstraintKind;
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    // Diagonal line l1 (30 x 40 => length 50) and nearly-level line l2 (dx = 20, dy = 1).
    h.app.run("sketch.line", json!({"points": [[0, 0], [30, 40]], "ids": ["l1"], "infer": false, "connect": false})).unwrap();
    h.app.run("sketch.line", json!({"points": [[50, 0], [70, 1]], "ids": ["l2"], "infer": false, "connect": false})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 240.0;
    h.app.cam.target = cad_values::Vec3::new(35.0, 25.0, 0.0);
    h.settle();

    let line_ends = |h: &Harness, id: &str| {
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let ci = sk.curve_index(id).unwrap();
        let solidcraft_engine::sketch::Shape::Line { a, b } = sk.shape(ci).unwrap() else { panic!("expected line") };
        (a, b)
    };

    // 1. Pick l1, then switch to Horizontal in the Sketch Palette while live editor is open: box stays open
    //    and focused, measured value switches to 30, and Enter commits DistanceX regardless of cursor.
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    h.step(&json!({"click": {"sketch": [15.0, 20.0]}})).unwrap();
    assert!(crate::dim_view::editing());
    h.frames(2);
    choose_orientation(&mut h, "horizontal");
    assert!(crate::dim_view::editing(), "choosing in the palette must keep the live editor open");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")), "editor retains focus");
    h.step(&json!({"text": "36"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(
        matches!(sketch_dimensions(&h).last(), Some(ConstraintKind::DistanceX { value, .. }) if (*value - 36.0).abs() < 1e-6),
        "Horizontal forced DistanceX: {:?}",
        sketch_dimensions(&h)
    );

    // 2. Choose Aligned before picking l1, move pointer past the end where Auto would infer
    //    Horizontal/Vertical, and verify Length is preserved.
    let (a, b) = line_ends(&h, "l1");
    let mid = [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5];
    let above = [mid[0], a.y.max(b.y) + 30.0];
    h.frames(2);
    choose_orientation(&mut h, "aligned");
    h.step(&json!({"click": {"sketch": mid}})).unwrap();
    h.step(&json!({"move": {"sketch": above}})).unwrap();
    h.settle();
    let (_, draft, _) = crate::dim_view::draft_preview().expect("aligned preview exists");
    assert!(matches!(draft.kind, ConstraintKind::Length { .. }), "Aligned keeps Length above the line: {:?}", draft.kind);
    h.step(&json!({"click": {"sketch": above}})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(matches!(sketch_dimensions(&h).last(), Some(ConstraintKind::Length { .. })), "{:?}", sketch_dimensions(&h));

    // 3. Pick two nearly-level points (l2.start and l2.end) and switch to Vertical via Sketch Palette.
    let (p0, p1) = line_ends(&h, "l2");
    h.frames(2);
    h.step(&json!({"click": {"sketch": [p0.x, p0.y]}})).unwrap();
    h.step(&json!({"click": {"sketch": [p1.x, p1.y]}})).unwrap();
    assert!(crate::dim_view::editing());
    h.frames(2);
    choose_orientation(&mut h, "vertical");
    assert!(crate::dim_view::editing(), "choosing in the Sketch Palette keeps the live editor open");
    h.step(&json!({"text": "5"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(
        matches!(sketch_dimensions(&h).last(), Some(ConstraintKind::DistanceY { value, .. }) if (*value - 5.0).abs() < 1e-6),
        "Vertical forced DistanceY on nearly-level points: {:?}",
        sketch_dimensions(&h)
    );

    h.step(&json!({"key": "Escape"})).unwrap();
    crate::dim_view::cancel();
}

/// #26398: with `shortcut_cycles_modes` enabled, pressing `D` while the Dimension tool is active
/// cycles orientations (`Auto` → `Aligned` → `Horizontal` → `Vertical` → `Auto`).
#[test]
fn dimension_orientation_shortcut_cycles_when_enabled() {
    use crate::dim_view::DimensionOrientation;
    crate::dim_view::cancel();
    let mut h = line([30.0, 40.0]);
    h.app.home.open = false;

    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().dimension_orientation, DimensionOrientation::Auto);

    h.app.preferences.shortcut_cycles_modes = true;
    for expected in [DimensionOrientation::Aligned, DimensionOrientation::Horizontal, DimensionOrientation::Vertical, DimensionOrientation::Auto] {
        h.step(&json!({"key": "D"})).unwrap();
        assert_eq!(h.app.tool.as_ref().unwrap().dimension_orientation, expected);
    }

    h.step(&json!({"key": "Escape"})).unwrap();
    crate::dim_view::cancel();
}

fn tap_size_pointer(h: &mut Harness, at: egui::Pos2, source: crate::input_sources::Source) {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame};
    h.frames(40);
    for (pressed, phase) in [(true, Phase::Down), (false, Phase::Up)] {
        let mut input = PointerFrame::default();
        let mut event = PointerEvent::new(source, 1, phase, at, 0.0);
        event.button = Some(0);
        event.buttons = u16::from(pressed);
        input.push(event);
        h.frame_with_input(
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ],
            input,
        );
    }
    h.frames(3);
}

fn tap_size_pick(h: &mut Harness, point: [f64; 2], source: crate::input_sources::Source) {
    let at = h.at(&json!({"sketch":point})).unwrap();
    tap_size_pointer(h, egui::pos2(at[0] as f32, at[1] as f32), source);
}

fn tap_size_open(h: &mut Harness, source: crate::input_sources::Source) {
    let rect = crate::scenario::rect_of("sketch:tap_size").expect("single direct-input selection offers a size");
    assert!(rect.height() >= 44.0 && rect.width() >= 44.0);
    tap_size_pointer(h, rect.center(), source);
}

#[test]
fn tap_size_adds_a_full_line_length_only_on_accept_and_undo_removes_it() {
    use crate::input_sources::Source;
    let mut h = line([20., 10.]);
    h.app.preferences.first_dimension_scales = false;
    let before = h.app.session.doc.to_json();
    tap_size_pick(&mut h, [6., 3.], Source::Pen);
    tap_size_open(&mut h, Source::Pen);
    assert!(crate::dim_view::editing(), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.to_json(), before, "opening the size is only a draft");
    assert!(h.widget("8").is_some(), "the existing editor follows pen input");
    type_value(&mut h, "30");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!(
        sketch
            .constraints
            .iter()
            .any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Length { value, .. } if (value - 30.).abs() < 1e-6))
    );
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    crate::dim_view::cancel();
}

#[test]
fn tap_size_edits_an_existing_circle_radius_without_adding_a_dimension() {
    use crate::input_sources::Source;
    let mut h = line([20., 0.]);
    h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":5})).unwrap();
    let param = h.app.run("sketch.dimension", json!({"entities":["c1"],"type":"radius","value":5})).unwrap()["param"].as_str().unwrap().to_string();
    h.settle();
    let count = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().constraints.len();
    tap_size_pick(&mut h, [10., 15.], Source::Pen);
    let expected = format!("R{}", crate::prefs::format_length(5., &h.app.session.doc.units, h.app.preferences.length_decimals));
    assert!(h.widget(&expected).is_some(), "the offer keeps the existing radius convention");
    tap_size_open(&mut h, Source::Pen);
    assert!(crate::dim_view::editing());
    type_value(&mut h, "7");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.param(&param).unwrap().expr, "7");
    assert_eq!(h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().constraints.len(), count);
    crate::dim_view::cancel();
}

#[test]
fn tap_size_refuses_an_over_constrained_size_without_adding_a_reference() {
    use crate::input_sources::Source;
    let mut h = line([20., 0.]);
    h.app.run("sketch.constraint.fix", json!({"entity":"l1"})).unwrap();
    h.settle();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    tap_size_pick(&mut h, [6., 0.], Source::Pen);
    tap_size_open(&mut h, Source::Pen);
    assert!(!crate::dim_view::editing());
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    let expected = tr!("ui.sketch_tap_size_fixed");
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some(expected));
}

#[test]
fn tap_size_touch_selection_offers_construction_geometry_and_mouse_selection_does_not() {
    use crate::input_sources::Source;
    let mut h = line([20., 0.]);
    h.app.run("sketch.construction", json!({"curves":["l1"],"value":true})).unwrap();
    h.settle();
    tap_size_pick(&mut h, [6., 0.], Source::Mouse);
    assert!(matches!(h.app.session.selection.as_slice(), [solidcraft_engine::Sel::SketchCurve { id, .. }] if id == "l1"));
    assert!(h.app.viewport.tap_size.is_none());
    tap_size_pick(&mut h, [12., 0.], Source::Touch);
    tap_size_open(&mut h, Source::Touch);
    assert!(crate::dim_view::editing() && h.widget("8").is_some());
    type_value(&mut h, "25");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!(sketch.curves[0].construction);
    assert!(
        sketch
            .constraints
            .iter()
            .any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Length { value, .. } if (value - 25.).abs() < 1e-6))
    );
    tap_size_pick(&mut h, [18., 0.], Source::Touch);
    let selected = h.app.session.selection.clone();
    let at = crate::scenario::rect_of("sketch:tap_size").unwrap().center();
    let mut mouse = crate::input_sources::PointerFrame::default();
    mouse.push(crate::input_sources::PointerEvent::new(Source::Mouse, 2, crate::input_sources::Phase::Move, at, 0.0));
    h.frame_with_input(vec![egui::Event::PointerMoved(at)], mouse);
    h.frames(3);
    assert!(h.app.viewport.tap_size.is_none());
    assert!(crate::scenario::rect_of("sketch:tap_size").is_none(), "switching to the mouse removes the direct-input control");
    assert_eq!(h.app.session.selection, selected, "mouse hover keeps the usual selection");
    tap_size_pick(&mut h, [18., 0.], Source::Mouse);
    assert!(h.app.viewport.tap_size.is_none());
    crate::dim_view::cancel();
}

#[test]
fn tap_size_new_circle_uses_diameter_and_new_arc_uses_radius_and_cancel_adds_nothing() {
    use crate::input_sources::Source;
    for (command, params, point, mark) in [
        ("sketch.circle.center", json!({"center":[10,10],"radius":5}), [10., 15.], "⌀"),
        ("sketch.arc.center_point", json!({"center":[10,10],"start":[15,10],"sweep":90}), [13.5355339, 13.5355339], "R"),
    ] {
        let mut h = line([20., 0.]);
        h.app.preferences.first_dimension_scales = false;
        h.app.run(command, params).unwrap();
        h.settle();
        let before = h.app.session.doc.to_json();
        tap_size_pick(&mut h, point, Source::Pen);
        tap_size_open(&mut h, Source::Pen);
        assert!(crate::dim_view::editing());
        type_value(&mut h, "12");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before, "Cancel leaves no size dimension");
        h.frames(5);
        tap_size_open(&mut h, Source::Pen);
        type_value(&mut h, "12");
        h.step(&json!({"key":"Enter"})).unwrap();
        h.settle();
        let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let dimension = sketch.constraints.iter().find(|c| c.param.is_some()).unwrap();
        assert!(match mark {
            "⌀" => matches!(dimension.kind, solidcraft_engine::sketch::ConstraintKind::Diameter { value, .. } if (value - 12.).abs() < 1e-6),
            _ => matches!(dimension.kind, solidcraft_engine::sketch::ConstraintKind::Radius { value, .. } if (value - 12.).abs() < 1e-6),
        });
        crate::dim_view::cancel();
    }
}

#[test]
fn tap_size_reuses_an_axis_dimension_when_orientation_makes_it_the_full_line_length() {
    use crate::input_sources::Source;
    for (end, point, orientation) in [([20., 0.], [6., 0.], "horizontal"), ([0., 20.], [0., 6.], "vertical")] {
        crate::dim_view::cancel();
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],end],"infer":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.app.cam.target = solidcraft_kernel::api::record::Vec3::new(end[0] * 0.5, end[1] * 0.5, 0.0);
        // Explicit orientation makes the axis distance the full length.
        h.app.run("sketch.constraint.horizontal_vertical", json!({"line":"l1","mode":orientation})).unwrap();
        let param =
            h.app.run("sketch.dimension", json!({"entities":["l1"],"type":orientation,"value":20})).unwrap()["param"].as_str().unwrap().to_string();
        h.settle();
        let count = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().constraints.len();
        tap_size_pick(&mut h, point, Source::Pen);
        tap_size_open(&mut h, Source::Pen);
        assert!(crate::dim_view::editing(), "{:?}", h.app.status);
        type_value(&mut h, "25");
        h.step(&json!({"key":"Enter"})).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.param(&param).unwrap().expr, "25");
        assert_eq!(h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().constraints.len(), count);
        crate::dim_view::cancel();
    }
}

#[test]
fn tap_size_edits_an_existing_dimension_while_persistent_dimensions_stay_hidden() {
    use crate::input_sources::Source;
    let mut h = line([20., 0.]);
    let param = h.app.run("sketch.dimension", json!({"entities":["l1"],"type":"length","value":20})).unwrap()["param"].as_str().unwrap().to_string();
    h.settle();
    crate::dim_view::edit_param(&h.app, &param);
    h.frames(3);
    h.app.run("sketch.options", json!({"show_dimensions":false})).unwrap();
    h.settle();
    assert!(h.widget(&format!("Dimension: {param}")).is_none(), "an ordinary editor keeps the existing hide-dimensions behaviour");
    crate::dim_view::cancel();
    tap_size_pick(&mut h, [6., 0.], Source::Pen);
    tap_size_open(&mut h, Source::Pen);
    assert!(crate::dim_view::editing());
    assert!(h.widget(&format!("Dimension: {param}")).is_some(), "the existing value editor is rendered despite hidden dimensions");
    assert!(h.widget("8").is_some(), "pen input still gets the shared pad");
    type_value(&mut h, "30");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.param(&param).unwrap().expr, "30");
    assert!(h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().view.hide_dimensions);
    crate::dim_view::cancel();
}

/// The plate of [`shown_dimensions`] with a changed value's rebuild computed off the window
/// thread as soon as it is asked for, held there until the returned sender lets it go (#29138).
fn shown_dimensions_off_thread() -> (Harness, std::sync::mpsc::Sender<()>) {
    let (mut h, _) = shown_dimensions();
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    let (finish, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    (h, finish)
}

/// Double-click the shown dimension `param`, type `typed` and press Enter: the features the frame
/// of Enter evaluated on the window thread, and the frame's wall time.
fn enter_shown_value(h: &mut Harness, param: &str, typed: &str) -> (usize, std::time::Duration) {
    let at = model_text(h, param);
    h.step(&json!({"click":at,"double":true})).unwrap();
    type_value(h, typed);
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    let began = std::time::Instant::now();
    solidcraft_engine::doc::progress::watch(window.clone(), || h.step(&json!({"key":"Enter"})).unwrap());
    (window.features().0, began.elapsed())
}

/// Frames until no value computes off the window thread or waits its turn, then until the view
/// has settled.
fn until_computed(h: &mut Harness) {
    let began = std::time::Instant::now();
    while h.app.deferred.is_some() || !h.app.deferred_queue.is_empty() {
        assert!(began.elapsed() < std::time::Duration::from_secs(300), "the value never came in");
        std::thread::yield_now();
        h.frame();
    }
    h.settle();
}

/// What a value leaves: the design, the undo steps, the status line and whether its box is open.
fn outcome(h: &Harness) -> (String, usize, Option<(String, bool)>, bool) {
    let status = h.app.status.as_ref().map(|(text, _, error)| (text.clone(), *error));
    (h.app.session.doc.to_json(), h.app.session.undo.len(), status, crate::dim_view::editing())
}

/// A value typed for a shown dimension rebuilds the plate off the window thread, as the
/// parameter table's change does (#29138): the frame of Enter evaluates no feature, the box waits
/// closed and the design is as it was until the value is in. Then the design, its one undo step
/// and the status line are those of the value applied at once (the frame of Enter evaluating the
/// sketch and the plate).
#[test]
fn a_shown_dimension_value_is_rebuilt_off_the_window_thread() {
    let (mut h, _) = shown_dimensions();
    let undo = h.app.session.undo.len();
    let (evaluated, _) = enter_shown_value(&mut h, "d2", "14");
    assert!(evaluated > 0, "applied at once, the frame of Enter evaluates the plate");
    h.settle();
    let at_once = outcome(&h);
    assert_eq!(at_once.1, undo + 1, "one undo step");
    crate::dim_view::cancel();

    let (mut h, finish) = shown_dimensions_off_thread();
    let before = h.app.session.doc.to_json();
    let (evaluated, _) = enter_shown_value(&mut h, "d2", "14");
    assert_eq!(evaluated, 0, "the frame of Enter evaluates nothing on the window thread");
    assert!(h.app.deferred.is_some(), "the rebuild computes beside the window");
    assert!(!crate::dim_view::editing(), "the box waits closed for the outcome");
    assert_eq!(h.app.session.doc.to_json(), before, "the design is as it was while it computes");
    finish.send(()).unwrap();
    until_computed(&mut h);
    assert_eq!(outcome(&h), at_once, "the same design, undo step, status line and closed box");
    assert!((plate_max(&h)[1] - 14.0).abs() < 1e-6, "{:?}", plate_max(&h));
    crate::dim_view::cancel();
}

/// A refused value computed off the window thread opens its box again with the value and the
/// error, the design untouched, as when it ran at once; Cancel while a value computes drops it
/// with the box closed and the design as it was.
#[test]
fn a_refused_or_cancelled_shown_dimension_value_off_the_window_thread() {
    let (mut h, _) = shown_dimensions();
    enter_shown_value(&mut h, "d2", "nowhere + 1");
    h.settle();
    let at_once = outcome(&h);
    assert!(at_once.2.as_ref().is_some_and(|(_, error)| *error) && at_once.3, "refused at once: {at_once:?}");
    crate::dim_view::cancel();

    let (mut h, finish) = shown_dimensions_off_thread();
    enter_shown_value(&mut h, "d2", "nowhere + 1");
    assert!(h.app.deferred.is_some() && !crate::dim_view::editing());
    finish.send(()).unwrap();
    until_computed(&mut h);
    assert_eq!(outcome(&h), at_once, "the same error, the box open again on the refused value");
    assert!(h.widget("Dimension: d2").is_some());
    crate::dim_view::cancel();

    let (mut h, finish) = shown_dimensions_off_thread();
    let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
    enter_shown_value(&mut h, "d2", "14");
    assert!(h.app.deferred.is_some());
    h.app.cancel_computing();
    finish.send(()).ok();
    h.frames(2);
    assert!(h.app.dim_waiting.is_empty() && !crate::dim_view::editing(), "the value goes with its computation");
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
}

/// Measurement (#29138), by hand or in the PR's job: how long the frame of Enter holds the window
/// for a value typed for a shown dimension that 60 holes read, applied at once (as main does,
/// `app.run` on the window thread) and computed off the window thread after the desktop's wait
/// (`APPLY_AT_ONCE`), and how long from Enter until the plate is rebuilt. Alternated, 3 runs each.
#[test]
#[ignore = "a measurement: --include-ignored"]
fn measure_the_window_held_by_a_shown_dimension_value() {
    fn plate_with_holes(off_thread: bool) -> Harness {
        crate::dim_view::cancel();
        let mut h = Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,100]})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":200,"text_at":[100,-8]})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["l2"],"value":100,"text_at":[210,50]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"sketch":sketch,"distance":10,"body_name":"Plate"})).unwrap();
        for i in 0..10 {
            for j in 0..6 {
                let base = [10 + 18 * i, 10 + 15 * j, -1];
                h.app.run("solid.cylinder", json!({"base":base,"axis":[0,0,1],"radius":"d2 / 50","height":12,"operation":"cut"})).unwrap();
            }
        }
        crate::browser::set_sketch_visible(&mut h.app, sketch, true);
        h.app.session.visibility.shown_dimensions.push(sketch);
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 400.0;
        h.app.cam.target = cad_values::Vec3::new(100.0, 50.0, 0.0);
        h.settle();
        h.app.apply_off_thread = off_thread.then_some(crate::dialogs::APPLY_AT_ONCE);
        h
    }
    for run in 0..3 {
        for off_thread in [false, true] {
            let mut h = plate_with_holes(off_thread);
            let typed = format!("{}", 110 + 10 * run);
            let (evaluated, held) = enter_shown_value(&mut h, "d2", &typed);
            let after = std::time::Instant::now();
            until_computed(&mut h);
            // From Enter until the plate is rebuilt and the view settled.
            let total = held + after.elapsed();
            assert_eq!(h.app.session.doc.param("d2").unwrap().expr, typed);
            let path = if off_thread { "head" } else { "main" };
            eprintln!(
                "DIM_HELD run={run} path={path} held_ms={:.1} evaluated_on_window={evaluated} total_ms={:.1}",
                held.as_secs_f64() * 1e3,
                total.as_secs_f64() * 1e3
            );
            crate::dim_view::cancel();
        }
    }
}

#[test]
fn focused_only_requires_the_pointer_over_the_dimension_editor() {
    let mut h = windowed([20., 0.]);
    h.call("ui.prefs", json!({"step_values": true, "wheel_focused_only": true, "smooth_wheel_zoom": false}));
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    h.step(&json!({"click":{"world":[10,6,0]}})).unwrap();
    h.frames(3);
    for (target, expected) in [("dimwin:up", "20 mm"), ("dimwin:value", "21 mm")] {
        let p = crate::scenario::handle_at(target).unwrap();
        let before = h.app.cam;
        h.call("ui.scroll", json!({"x":p.x, "y":p.y, "delta":40.0}));
        h.frames(2);
        assert_eq!(draft_value(), expected, "{target}");
        if target == "dimwin:up" {
            assert!(h.app.cam.distance < before.distance, "the wheel over an arrow zooms the view");
        } else {
            assert_eq!(h.app.cam, before, "the focused value field keeps the wheel");
        }
    }
    crate::dim_view::cancel();
}

/// Automatic placement is always the first row under the Sketch palette's More, off by default,
/// with or without the Dimension tool, so it never moves (#29994). A click there before the tool
/// starts turns placement on for the next Dimension tool.
#[test]
fn automatic_placement_is_always_the_first_row_under_more() {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.settle();
    assert!(!crate::dim_view::auto_place(), "off by default");
    assert!(crate::scenario::handle_at("sketch_palette:toggle:dimension_auto_place").is_none(), "folded under More");
    let more = crate::scenario::handle_at("sketch_palette:options_fold").expect("palette's More fold");
    h.call("ui.click", json!({"x": more.x, "y": more.y}));
    h.frames(2);
    let first_under_more = || {
        let row = crate::scenario::rect_of("sketch_palette:toggle:dimension_auto_place").expect("the row under More");
        let fold = crate::scenario::handle_at("sketch_palette:options_fold").expect("palette's More fold");
        let next = crate::scenario::rect_of("sketch_palette:toggle:constraint_glyphs_selected_only").expect("More's next row");
        assert!(row.top() > fold.y && row.bottom() <= next.top() + 1.0, "row {row:?} is first under More {fold:?}, before {next:?}");
        row
    };
    let row = first_under_more();
    h.call("ui.click", json!({"x": row.center().x, "y": row.center().y}));
    assert!(crate::dim_view::auto_place(), "a click before the tool turns placement on");
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    h.frames(2);
    first_under_more();
}

/// #29994 review: with More folded, a value being typed survives the click that opens More, past
/// the editor's first frames (`FRESH`, which forgive a lost focus), and the click on Automatic
/// placement under it: Enter then adds the dimension with the typed value. (Before, the click on
/// More's folded header lost the focus and cancelled the draft.)
#[test]
fn opening_more_keeps_a_value_being_typed() {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [20, 15], "radius": 5})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 260.0;
    h.app.cam.target = cad_values::Vec3::new(20.0, 15.0, 0.0);
    h.settle();
    crate::dim_view::set_auto_place(false);
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"world": [25, 15, 0]}})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::editing(), "picking the circle opens its value");
    h.step(&json!({"text": "12"})).unwrap();
    h.frames(8);
    assert!(crate::dim_view::editing(), "the typed value is open past its first frames");
    assert!(crate::scenario::handle_at("sketch_palette:toggle:dimension_auto_place").is_none(), "More is folded");
    let more = crate::scenario::handle_at("sketch_palette:options_fold").expect("palette's More fold");
    h.call("ui.click", json!({"x": more.x, "y": more.y}));
    h.frames(2);
    assert!(crate::dim_view::editing(), "opening More keeps the value");
    let row = crate::scenario::rect_of("sketch_palette:toggle:dimension_auto_place").expect("Automatic placement under More");
    h.call("ui.click", json!({"x": row.center().x, "y": row.center().y}));
    h.frames(2);
    assert!(crate::dim_view::editing(), "turning placement on keeps the value");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let typed =
        sketch.constraints.iter().filter_map(|c| c.param.as_deref()).filter(|p| h.app.session.doc.param(p).is_some_and(|x| x.expr == "12")).count();
    assert_eq!(typed, 1, "Enter adds the dimension with the typed 12");
    crate::dim_view::set_auto_place(false);
}

/// #29994: with Automatic placement the value of a dimension being typed sits at the chosen
/// spot, not under the pointer, so the click that places it lands outside the value's box. That
/// click places the value; it must not close it. A circle picked for its diameter, then a click
/// beside it, keeps the value open, and Enter adds the diameter. (Before the fix the box lost
/// the keyboard on that click and closed: the bracket example's two Ø10 never committed.)
#[test]
fn a_placing_click_away_from_the_automatic_spot_keeps_the_value() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [20, 15], "radius": 5})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 260.0;
    h.app.cam.target = cad_values::Vec3::new(20.0, 15.0, 0.0);
    h.settle();
    crate::dim_view::set_auto_place(true);
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    h.frames(3);
    let dims = |h: &Harness| {
        h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().constraints.iter().filter(|c| c.param.is_some()).count()
    };
    let before = dims(&h);
    h.step(&json!({"click": {"world": [25, 15, 0]}})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::editing(), "picking the circle opens its value");
    h.step(&json!({"click": {"world": [45, 15, 0]}})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::editing(), "the placing click keeps the value open");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    assert_eq!(dims(&h), before + 1, "Enter adds the diameter");
    crate::dim_view::set_auto_place(false);
}

/// Another tab coming in while a dimension's arrowhead is held gives the drag up: its release
/// used to change the feature with the same id in the design that came in.
#[test]
fn another_tab_gives_up_a_held_feature_value_drag() {
    let (mut h, distance) = plate_values_shown();
    let grip = crate::scenario::handle_at(&format!("feature_value:{distance}")).unwrap();
    // A second tab with the same plate.
    crate::documents::duplicate(&mut h.app, 0);
    let second = h.app.docs.active;
    let first = 0;
    assert_ne!(second, first);
    crate::documents::switch(&mut h.app, first);
    h.settle();
    let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    h.frame_with(vec![egui::Event::PointerMoved(grip)]);
    h.frame_with(vec![button(grip, true)]);
    for k in 1..=4 {
        h.frame_with(vec![egui::Event::PointerMoved(grip - egui::vec2(0.0, 10.0 * k as f32))]);
    }
    assert!(crate::feature_dims::dragging(), "the arrowhead is held");
    let undo = h.app.session.undo.len();
    h.app.run("view.next_tab", json!({})).unwrap();
    assert_eq!(h.app.docs.active, second);
    assert!(!crate::feature_dims::dragging(), "the drag stays with its design");
    h.frame_with(vec![button(grip - egui::vec2(0.0, 40.0), false)]);
    h.settle();
    assert_eq!(plate_height(&h), 5.0, "the other plate keeps its height");
    assert_eq!(h.app.session.undo.len(), 0, "and gets no undo step");
    crate::documents::switch(&mut h.app, first);
    h.settle();
    assert_eq!((plate_height(&h), h.app.session.undo.len()), (5.0, undo), "nothing was applied");
}

/// #41133: beside a second Model tile, which shows the sketch too, the tile that edits a sketch still
/// picks what it drew: a click on a dimension's value selects it and a double-click opens it, a click
/// on a constraint's glyph selects the constraint, and a double-click on a group's glyph opens the
/// group.
#[test]
fn a_sketchs_values_and_glyphs_are_picked_beside_a_second_tile() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let sides = h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 30]})).unwrap()["created"]["curves"].clone();
    let made = h.app.run("sketch.dimension", json!({"entities": [sides[0]], "text_at": [30, 15]})).unwrap();
    let value = made["created"]["dimensions"][0].as_str().unwrap().to_string();
    let circle = h.app.run("sketch.circle.center", json!({"center": [45, 8], "radius": 4})).unwrap()["created"]["curves"].clone();
    let group =
        h.app.run("sketch.group.make", json!({"curves": circle, "scale": "fixed", "name": "Round"})).unwrap()["group"].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view": "top"}));
    h.settle();
    assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
    h.frames(10);
    let shown = h.app.viewport.rect.unwrap();
    let free = |h: &Harness, at: egui::Pos2| shown.contains(at) && !crate::shell::covered(&h.app, at);
    let picked = |h: &Harness| h.app.session.selection.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>();

    let at = crate::dim_view::text_at(&value).expect("the value is drawn");
    assert!(free(&h, at), "the value lies free in the shown tile: {at:?}");
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::SketchConstraint { id: value.clone() }], "{:?}", picked(&h));
    // Past the double-click time: else the click above counts as the first of three, the second
    // opens the value and the third, outside its box, accepts and closes it.
    h.frames(40);
    h.step(&json!({"click": [at.x, at.y], "double": true})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::editing(), "a double-click opens the value");
    crate::dim_view::cancel();
    h.app.session.selection.clear();
    h.frames(40);

    let glyphs = crate::sketch_tools::glyph_positions();
    let (id, at) = glyphs.iter().find(|(_, at)| free(&h, *at)).cloned().unwrap_or_else(|| panic!("a free glyph: {glyphs:?}"));
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::SketchConstraint { id }], "{:?}", picked(&h));
    h.app.session.selection.clear();
    h.frames(40);

    let at = crate::scenario::handle_at(&format!("sketch:group-glyph:{group}")).expect("the group's glyph is drawn");
    assert!(free(&h, at), "the group's glyph lies free in the shown tile: {at:?}");
    h.step(&json!({"click": [at.x, at.y], "double": true})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_some(), "a double-click opens the group's window");
}

/// The names of the driven dimensions of the sketch being edited, in order.
fn driven_names(h: &Harness) -> Vec<Option<String>> {
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    sk.constraints.iter().filter(|c| c.driven).map(|c| c.driven_param.clone()).collect()
}

/// The Dimension tool places a driven dimension on `l1`, whose length is dimensioned already, with
/// its text at (10, `y`).
fn place_driven(h: &mut Harness, y: f64) {
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    h.step(&json!({"move":{"world":[10,y,0]}})).unwrap();
    h.settle();
    h.step(&json!({"click":{"world":[10,y,0]}})).unwrap();
    assert!(!crate::dim_view::editing(), "a driven dimension has no value to edit");
}

/// A 20 mm line with its length, and a 12 mm one with `d2`.
fn two_lines() -> Harness {
    let mut h = line([20., 0.]);
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"20 mm","text_at":[10,8]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l2"],"value":12,"text_at":[6,-16]})).unwrap();
    h.settle();
    h
}

/// Click the driven dimension `id` while `2 * ` is typed as the value of `d2`.
fn use_in_d2(h: &mut Harness, id: &str) {
    h.app.tool = None;
    crate::dim_view::edit_param(&h.app, "d2");
    h.frames(5);
    type_value(h, "2 * ");
    h.frames(40);
    h.step(&json!({"click":{"dimension":id}})).unwrap();
    h.frames(40);
}

fn driven_id(h: &Harness) -> String {
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    sk.constraints.iter().find(|c| c.driven).unwrap().id.clone()
}

/// #37434: with the Dimension tool's "Auto-name driven dimensions" on (off by default), a
/// dimension it places driven has the name the prompt suggests at once: hovering shows it, a click
/// while another value is typed inserts it without asking, and one undo takes it away with its
/// dimension. Off, the dimension has no name and the click asks, as before.
#[test]
fn a_new_driven_dimension_gets_a_readable_name_when_the_tool_says_so() {
    for on in [false, true] {
        let mut h = two_lines();
        assert!(!h.app.preferences.driven_dimension_auto_names, "off by default");
        h.app.preferences.driven_dimension_auto_names = on;
        let (original, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
        place_driven(&mut h, 16.);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert_eq!(driven_names(&h), [on.then(|| "sketch1_length".to_string())], "on: {on}");
        let placed = h.app.session.doc.to_json();
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), original, "on: {on}");
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), placed);

        h.app.tool = None;
        h.settle();
        let driven = driven_id(&h);
        h.step(&json!({"move":{"dimension":driven}})).unwrap();
        h.frames(2);
        assert_eq!(crate::dim_view::hover_tip().as_deref(), on.then_some("Parameter sketch1_length = 20 mm"));
        use_in_d2(&mut h, &driven);
        assert_eq!(h.widget("Name the driven dimension").is_some(), !on, "only an unnamed one asks for a name");
        // Off, Enter takes the name the prompt suggests: the same one.
        h.step(&json!({"key":"Enter"})).unwrap();
        if !on {
            h.frames(3);
            h.step(&json!({"key":"Enter"})).unwrap();
        }
        assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
        assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "2 * sketch1_length", "on: {on}");
        crate::dim_view::cancel();
    }
}

/// With the option on, a driven dimension made without a name is named by the click that uses it,
/// with no prompt, and by nothing else: turning the option on renames nothing. The value being
/// typed goes on, for a dimension there is and for a new one.
#[test]
fn a_click_names_an_unnamed_driven_dimension_without_asking() {
    for new in [false, true] {
        let mut h = line([20., 0.]);
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":20,"text_at":[10,8]})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["l1.start","l1.end"],"driven":true,"text_at":[10,20]})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,-10],[12,-10]],"infer":false})).unwrap();
        if !new {
            h.app.run("sketch.dimension", json!({"entities":["l2"],"value":12,"text_at":[6,-16]})).unwrap();
        }
        let before = h.app.session.doc.to_json();
        h.app.preferences.driven_dimension_auto_names = true;
        h.settle();
        assert_eq!(h.app.session.doc.to_json(), before, "turning it on changes no design");
        let driven = driven_id(&h);
        if new {
            place(&mut h, &[[6., -10.]], [6., -16.]);
            type_value(&mut h, "2 * ");
            h.frames(40);
            h.step(&json!({"click":{"dimension":driven}})).unwrap();
            h.frames(40);
        } else {
            use_in_d2(&mut h, &driven);
        }
        assert!(h.widget("Name the driven dimension").is_none(), "no prompt");
        assert_eq!(driven_names(&h), [Some("sketch1_distance".to_string())], "{:?}", h.app.status);
        assert!(crate::dim_view::editing(), "the value stays open for more typing: {:?}", h.app.status);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!crate::dim_view::editing(), "{:?}", h.app.status);
        assert_eq!(h.app.session.doc.param("d2").unwrap().expr, "2 * sketch1_distance", "new: {new}");
        assert!((h.app.session.doc.eval("d2", solidcraft_engine::doc::expr::Kind::Length).unwrap() - 40.).abs() < 1e-6);
        crate::dim_view::cancel();
    }
}

/// An automatic name is not one an expression still uses though its dimension is deleted: that
/// expression goes on failing, and does not take what the new dimension measures.
#[test]
fn an_automatic_name_is_not_a_deleted_one_that_is_still_used() {
    let mut h = two_lines();
    h.app.preferences.driven_dimension_auto_names = true;
    place_driven(&mut h, 16.);
    h.app.run("parameters.add", json!({"name":"half","expression":"sketch1_length / 2"})).unwrap();
    let driven = driven_id(&h);
    h.app.run("sketch.delete", json!({"entities":[driven]})).unwrap();
    place_driven(&mut h, 18.);
    assert_eq!(driven_names(&h), [Some("sketch1_length2".to_string())], "{:?}", h.app.status);
    assert!(h.app.session.doc.eval("half", solidcraft_engine::doc::expr::Kind::Length).is_err(), "it still names what is missing");
    crate::dim_view::cancel();
}

/// "Start names with sketch_" puts it in front of a name that has no `sketch` of its own, and only
/// while names are automatic.
#[test]
fn sketch_goes_in_front_of_a_name_from_a_renamed_sketch() {
    for (sketch, auto, prefix, expected) in [
        ("Base plate", true, false, Some("base_plate_length")),
        ("Base plate", true, true, Some("sketch_base_plate_length")),
        ("Base plate", false, true, None),
        ("Sketch1", true, true, Some("sketch1_length")),
        ("2024", true, true, Some("sketch_length")),
    ] {
        let mut h = two_lines();
        let id = h.app.session.active_sketch.unwrap();
        if sketch != "Sketch1" {
            h.app.run("timeline.rename", json!({"feature":id,"name":sketch})).unwrap();
        }
        assert!(!h.app.preferences.driven_dimension_name_prefix, "off by default");
        h.app.preferences.driven_dimension_auto_names = auto;
        h.app.preferences.driven_dimension_name_prefix = prefix;
        place_driven(&mut h, 16.);
        assert_eq!(driven_names(&h), [expected.map(str::to_string)], "{sketch}, {auto}, {prefix}: {:?}", h.app.status);
        crate::dim_view::cancel();
    }
}

/// The two options are rows of the Sketch panel while the Dimension tool runs, the second only
/// while the first is on, and in no other tool. A click on one keeps a value being typed.
#[test]
fn the_dimension_tool_offers_the_naming_options_in_the_sketch_panel() {
    const NAMES: &str = "sketch_palette:toggle:driven_dimension_auto_names";
    const PREFIX: &str = "sketch_palette:toggle:driven_dimension_name_prefix";
    let row = |name: &str| crate::scenario::rect_of(name).map(|r| r.center());
    // In view as the panel opens, with no scrolling.
    let click = |h: &mut Harness, name: &str| {
        let shown = crate::scenario::rect_of("sketch_palette:options").expect("the panel's rows");
        let row = crate::scenario::rect_of(name).expect("the row shows");
        assert!(row.top() >= shown.top() - 1.0 && row.bottom() <= shown.bottom() + 1.0, "{name}: {row:?} in {shown:?}");
        let at = row.center();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(3);
    };
    let mut h = line([20., 0.]);
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.settle();
    h.step(&json!({"start":"sketch.line"})).unwrap();
    h.frames(3);
    assert!(row(NAMES).is_none() && row(PREFIX).is_none(), "not a mode of the Line tool");
    h.step(&json!({"key":"Escape"})).unwrap();
    place(&mut h, &[[10., 0.]], [10., 8.]);
    type_value(&mut h, "25");
    h.frames(3);
    assert!(row(PREFIX).is_none(), "only with automatic names");
    click(&mut h, NAMES);
    assert!(h.app.preferences.driven_dimension_auto_names);
    assert!(crate::dim_view::editing(), "the value being typed stays");
    click(&mut h, PREFIX);
    assert!(h.app.preferences.driven_dimension_name_prefix);
    assert!(crate::dim_view::editing(), "the value being typed stays");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param("d1").unwrap().expr, "25", "{:?}", h.app.status);
    h.step(&json!({"start":"sketch.dimension"})).unwrap();
    h.frames(3);
    click(&mut h, NAMES);
    assert!(!h.app.preferences.driven_dimension_auto_names);
    assert!(row(PREFIX).is_none());
    crate::dim_view::cancel();
}

/// A value typed in a millimetre design is saved as a bare number. After a change to inches,
/// opening it and pressing Enter keeps its size, also when the dimension has a unit of its own.
#[test]
fn enter_on_a_saved_millimetre_value_keeps_its_size_in_an_inch_design() {
    // (typed in the millimetre design, the dimension's own unit set in the inch design, size)
    for (typed, unit, mm) in [("20", None, 20.0), ("12 + 8", None, 20.0), ("=20", None, 20.0), ("2", Some("cm"), 20.0), ("20", Some("in"), 508.0)] {
        let mut h = line([20., 0.]);
        place(&mut h, &[[10., 0.]], [10., 8.]);
        type_value(&mut h, typed);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert_eq!(h.app.session.doc.param("d1").unwrap().expr, typed, "{:?}", h.app.status);
        h.app.run("document.units", json!({"units":"in"})).unwrap();
        if let Some(unit) = unit {
            h.app.run("parameters.change", json!({"name":"d1","expression":typed,"unit":unit})).unwrap();
        }
        h.frames(4);
        let at = crate::dim_view::text_at("d1").expect("drawn");
        assert!(crate::dim_view::double_click(&mut h.app, at), "the value opens");
        h.frames(4);
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(4);
        assert!(!crate::dim_view::editing(), "{typed}: the value is taken, {:?}", h.app.status);
        let doc = &h.app.session.doc;
        let value = doc.eval("d1", solidcraft_engine::doc::expr::Kind::Length).unwrap();
        assert!((value - mm).abs() < 1e-9, "{typed}: {value} mm, saved as `{}`", doc.param("d1").unwrap().expr);
        crate::dim_view::cancel();
    }
}
