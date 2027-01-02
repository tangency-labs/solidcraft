use super::*;
use crate::scenario::Harness;

/// Find Value on `wall`, 2 mm: the thickness of a 100 x 10 plate beside a 10 mm cube. The plate's
/// height is kept as a measurement.
fn window() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.mass_unit = "g".into();
    h.app.run("parameters.add", json!({"name": "wall", "expression": "2 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 100, "width": 10, "height": "wall", "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 50, 0], "operation": "new", "body_name": "Cube"})).unwrap();
    h.app
        .run("measurement.add", json!({"name": "Height", "value": "length", "items": [{"type": "edge", "body": "Plate", "at": [0, 0, 1]}]}))
        .unwrap();
    h.step(&json!({"start": "parameters.change"})).unwrap();
    h.frames(6);
    click(&mut h, "param:menu:wall");
    click(&mut h, "menu:find_value");
    h
}

fn click(h: &mut Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    h.frames(3);
}

fn find(h: &mut Harness) -> &mut FindValue {
    h.app.params.as_mut().and_then(|d| d.goal.as_mut()).expect("Find Value is open")
}

/// Finds the value for a height of 3 mm. The window draws first: without the Body row Find moves up.
fn find_height(h: &mut Harness) {
    let f = find(h);
    (f.form.goal, f.form.target) = (2, "3".into());
    h.frames(3);
    click(h, "parameter_goal:ok");
}

/// What Find would ask for with the window as it is now.
fn asked(h: &mut Harness) -> Result<Value, String> {
    let f = h.app.params.as_mut().and_then(|d| d.goal.take()).expect("Find Value is open");
    let p = f.params(&mut h.app.session);
    h.app.params.as_mut().expect("Parameters is open").goal = Some(f);
    p
}

#[test]
fn what_is_typed_goes_out_in_the_units_of_the_command() {
    let mut h = window();
    let f = find(&mut h);
    assert_eq!((f.form.from.as_str(), f.form.to.as_str()), ("1 mm", "4 mm"), "half and twice what it is now");
    assert_eq!(f.bodies, ["Plate", "Cube"]);
    f.form.target = "500".into();
    let p = asked(&mut h).unwrap();
    assert_eq!(p, json!({"parameter": "wall", "from": 1.0, "to": 4.0, "goal": "mass", "target": 500.0}));
    assert_eq!(find(&mut h).unit(), "g");
    let f = find(&mut h);
    (f.form.target, f.form.from, f.form.step, f.form.body) = ("0.5 kg".into(), "0.1 cm".into(), "wall / 4".into(), 2);
    let p = asked(&mut h).unwrap();
    assert_eq!(p, json!({"parameter": "wall", "from": 1.0, "to": 4.0, "goal": "mass", "target": 500.0, "step": 0.5, "item": "Cube"}));
    assert_eq!(find(&mut h).unit(), "kg", "the results are shown in the unit typed");
    // A kept measurement goes by its name, whatever body was chosen before.
    let f = find(&mut h);
    (f.form.goal, f.form.target) = (2, "0.3 cm".into());
    let p = asked(&mut h).unwrap();
    assert_eq!((&p["goal"], &p["item"], &p["target"]), (&json!("measurement"), &json!("Height"), &json!(3.0)));
    find(&mut h).form.target = "3 kg".into();
    assert!(asked(&mut h).is_err_and(|why| why.starts_with("3 kg: ")));
    let f = find(&mut h);
    (f.form.target, f.form.from) = ("3".into(), "5 mm".into());
    assert_eq!(asked(&mut h), Err(tr!("parameters.goal.limits").to_owned()));
}

#[test]
fn numbers_are_shown_to_six_digits() {
    let numbers = [shown(1.340_000_4, "mm"), shown(900.0, "g"), shown(0.000_512, "kg"), shown(1_234_567.8, "mm³"), shown(1.0 / 3.0, "")];
    assert_eq!(numbers, ["1.34 mm", "900 g", "0.000512 kg", "1234570 mm³", "0.333333"]);
}

/// The answer goes when what it answers changes: a box, or the design.
#[test]
fn an_answer_holds_until_something_changes() {
    let mut h = window();
    find_height(&mut h);
    assert!(find(&mut h).value().is_some_and(|value| (value - 3.0).abs() < 1e-3));
    h.run(&json!([{"click": {"handle": "dialog:Target"}}, {"text": "1"}])).unwrap();
    assert!(find(&mut h).found.is_none(), "another target");
    find_height(&mut h);
    assert!(find(&mut h).found.is_some());
    let corner = json!({"length": 1, "width": 1, "height": 1, "corner": [0, 90, 0], "operation": "new", "body_name": "Chip"});
    h.app.run("solid.box", corner).unwrap();
    h.frames(2);
    let f = find(&mut h);
    assert!(f.found.is_none() && f.error.is_none(), "another design");
    assert_eq!((f.bodies.len(), f.form.goal, f.form.target.as_str()), (3, 2, "3"), "the new body is offered, and what was chosen stays");
    h.app.run("measurement.delete", json!({"measurement": h.app.session.doc.measurements[0].id})).unwrap();
    h.frames(2);
    assert_eq!(find(&mut h).form.goal, 0, "the measurement chosen is gone");
    h.app.run("parameters.rename", json!({"name": "wall", "new_name": "thick"})).unwrap();
    h.frames(2);
    assert!(h.app.params.as_ref().is_some_and(|d| d.goal.is_none()), "and so is the parameter");
}

/// A click on Parameters doesn't bring it in front of Find Value.
#[test]
fn find_value_stays_in_front_of_parameters() {
    let mut h = window();
    click(&mut h, "param:star:wall");
    let place = |id: &str| h.ctx.memory(|memory| memory.layer_ids().position(|layer| layer.id == egui::Id::unique(id)));
    let (parameters, find_value) = (place("sc_params_dialog"), place("sc_parameter_goal"));
    assert!(parameters.is_some() && find_value > parameters, "{find_value:?} over {parameters:?}");
}

/// A count opens in steps of 1.
#[test]
fn a_count_opens_with_a_step_of_one() {
    let mut h = window();
    h.app.run("parameters.add", json!({"name": "holes", "expression": "5", "unit": ""})).unwrap();
    let row = rows(&mut h.app).into_iter().find(|r| r.name == "holes").unwrap();
    let f = FindValue::new(&mut h.app, &row);
    assert_eq!((f.form.from.as_str(), f.form.to.as_str(), f.form.step.as_str()), ("2.5", "10", "1"));
}

/// Cancel in Parameters puts back what Find Value set, as it does an expression typed in the table.
#[test]
fn cancel_puts_back_what_was_applied() {
    let mut h = window();
    let wall = |h: &Harness| h.app.session.doc.param("wall").map(|p| p.expr.clone()).unwrap_or_default();
    find_height(&mut h);
    click(&mut h, "parameter_goal:ok");
    assert_eq!(wall(&h), "3 mm");
    assert!(h.app.params.as_ref().is_some_and(|d| d.goal.is_none()));
    click(&mut h, "dialog:cancel");
    assert_eq!(wall(&h), "2 mm");
}

/// Beside the window the boxes wait. Cancel and Escape stop the search and keep the window, and the
/// next Escape closes only this window.
#[test]
fn a_search_beside_the_window_can_be_cancelled() {
    let mut h = window();
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    let (release, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate)));
    find(&mut h).form.target = "0.005".into();
    click(&mut h, "parameter_goal:ok");
    let progress = find(&mut h).search.as_ref().map(|search| search.progress.clone()).expect("a search is running");
    assert!(find(&mut h).found.is_none());
    click(&mut h, "parameter_goal:cancel");
    assert!(progress.is_cancelled() && find(&mut h).search.is_none());
    click(&mut h, "parameter_goal:ok");
    assert!(find(&mut h).search.is_some());
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(find(&mut h).search.is_none(), "Escape stops it too");
    click(&mut h, "dialog:Goal");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.params.as_ref().is_some_and(|d| d.goal.is_some()), "a list open closes first");
    click(&mut h, "parameter_goal:ok");
    assert!(find(&mut h).search.is_some());
    drop(release);
    for _ in 0..2000 {
        h.frame();
        if find(&mut h).search.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(find(&mut h).found.is_some());
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.params.as_ref().is_some_and(|d| d.goal.is_none()), "Parameters stays open");
}
