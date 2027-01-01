use super::*;
use solidcraft_derive::json;
use solidcraft_doc::drawing::dimension::{ContactSurface, EdgePick};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn refused(s: &mut Session, command: &str, params: Value) -> String {
    match s.execute(command, &params) {
        Ok(reply) => panic!("{command} should refuse: {reply}"),
        Err(e) => e.to_string(),
    }
}

fn saved(s: &Session) -> String {
    serde_json::to_string(&*s.doc).unwrap()
}

/// `annotation.suggest`, which has to leave the design and the undo steps alone.
fn suggest(s: &mut Session, params: Value) -> Value {
    let before = (saved(s), s.undo.len(), s.redo.len());
    let reply = run(s, SUGGEST, params);
    assert_eq!((saved(s), s.undo.len(), s.redo.len()), before, "a suggestion changes nothing");
    reply
}

/// What `annotation.suggest.accept` refuses: nothing is changed, and there is no undo step.
fn held_back(s: &mut Session, params: Value) -> Vec<Value> {
    let before = (saved(s), s.undo.len(), s.redo.len());
    let reply = run(s, ACCEPT, params);
    assert_eq!(reply["applied"], false, "{reply}");
    assert_eq!((saved(s), s.undo.len(), s.redo.len()), before, "what is held back changes nothing");
    assert_eq!(reply["created"], json!([]));
    reply["issues"].as_array().unwrap().iter().filter(|i| i["blocks"] == true).cloned().collect()
}

fn accepted(s: &mut Session, params: Value) -> Value {
    let steps = s.undo.len();
    let reply = run(s, ACCEPT, params);
    assert_eq!(reply["applied"], true, "{reply}");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    reply
}

fn role(s: &mut Session, face: Value, function: &str) -> u64 {
    run(s, "annotation.role.set", json!({"set": {"faces": [face], "function": function}}))["role"].as_u64().unwrap()
}

fn row<'a>(reply: &'a Value, id: &str) -> &'a Value {
    let all = reply["suggestions"].as_array().unwrap();
    all.iter().find(|x| x["id"] == id).unwrap_or_else(|| panic!("no {id} in {:?}", all.iter().map(|x| &x["id"]).collect::<Vec<_>>()))
}

fn ids(reply: &Value) -> Vec<String> {
    reply["suggestions"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_owned()).collect()
}

fn count(s: &Session) -> (usize, usize, usize) {
    let planes = &s.doc.annotations.planes;
    let dimensions = planes.iter().flat_map(|p| &p.sketch.constraints).filter(|c| c.kind.is_dimension()).count();
    (planes.iter().map(|p| p.datums.len()).sum(), planes.iter().map(|p| p.frames.len()).sum(), dimensions)
}

/// An 80 × 50 × 10 plate: Bore 1 (⌀10 at 20, 25) is split into two half cylinders at y 25, Bore 2 (⌀8
/// at 60, 25) is one.
fn plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 25], "diameter": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Plate", "at": [[5, 5]]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 4, "height": 12, "base": [60, 25, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"], "name": "Bore 2"}),
    );
    run(&mut s, "solid.split_face", json!({"faces": [HALF], "body": "Plate", "plane": {"origin": [0, 25, 0], "normal": [0, 1, 0]}}));
    s
}

const BOTTOM: [f64; 3] = [40.0, 5.0, 0.0];
const HALF: [f64; 3] = [20.0, 30.0, 5.0];
const OTHER_HALF: [f64; 3] = [20.0, 20.0, 5.0];
const BORE_2: [f64; 3] = [60.0, 29.0, 5.0];

/// The plate with its three functions: what the part lies on, what centres it, what stops it turning.
fn plate_with_functions() -> (Session, [u64; 3]) {
    let mut s = plate();
    let support = role(&mut s, json!(BOTTOM), "support");
    let centre = run(&mut s, "annotation.role.set", json!({"set": {"faces": [HALF], "function": "centring", "with_compatible": true}}));
    let pin = role(&mut s, json!(BORE_2), "locating_pin");
    (s, [support, centre["role"].as_u64().unwrap(), pin])
}

/// A turned shaft about Z: seats of ⌀20 at z 0 to 20 and 60 to 80, a shoulder at z 20, a seal face
/// of ⌀16 up to z 95 and a ring groove of ⌀14 from z 95 to 97.
fn shaft() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    let profile =
        [[0, 0], [10, 0], [10, 20], [15, 20], [15, 60], [10, 60], [10, 80], [8, 80], [8, 95], [7, 95], [7, 97], [8, 97], [8, 100], [0, 100], [0, 0]];
    run(&mut s, "sketch.line", json!({"points": profile}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "y", "body_name": "Shaft"}));
    s
}

/// The shaft's functions: two seats, the shoulder, the seal and the groove's side, each whole however
/// many faces the turned body has there.
fn shaft_with_functions() -> (Session, [u64; 5]) {
    let mut s = shaft();
    let role = |s: &mut Session, face: Value, function: &str| {
        let set = json!({"faces": [face], "function": function, "with_compatible": true});
        run(s, "annotation.role.set", json!({"set": set}))["role"].as_u64().unwrap()
    };
    let one = role(&mut s, json!([0, 10, 10]), "bearing_seat");
    let two = role(&mut s, json!([0, 10, 70]), "bearing_seat");
    let stop = role(&mut s, json!([0, 12.5, 20]), "stop");
    let seal = role(&mut s, json!([0, 8, 88]), "seal");
    let groove = role(&mut s, json!([0, 7.5, 95]), "retaining_groove");
    (s, [one, two, stop, seal, groove])
}

/// #36625, first acceptance test: the halves of a bore go together once the person says so, the
/// three datums hold 3, 2 and 1 movements, and without the pin the turn about Bore 1 stays free.
#[test]
fn a_plate_is_seated_centred_and_kept_from_turning_and_says_what_a_missing_pin_leaves_free() {
    let mut s = plate();
    let support = role(&mut s, json!(BOTTOM), "support");
    let half = run(&mut s, "annotation.role.set", json!({"set": {"faces": [HALF], "function": "centring"}}));
    let centre = half["role"].as_u64().unwrap();
    // One half was picked: the other one is only named, never taken along silently.
    assert_eq!((half["faces"].as_array().unwrap().len(), half["compatible"].as_array().unwrap().len()), (1, 1), "{half}");
    let whole = run(&mut s, "annotation.role.set", json!({"role": centre, "set": {"with_compatible": true}}));
    assert_eq!((whole["faces"].as_array().unwrap().len(), whole["compatible"].as_array().unwrap().len()), (2, 0), "{whole}");
    // Both halves have a function now: neither can have another one.
    for face in [HALF, OTHER_HALF] {
        refused(&mut s, "annotation.role.set", json!({"set": {"faces": [face], "function": "press_fit"}}));
    }
    let pin = role(&mut s, json!(BORE_2), "locating_pin");

    let reply = suggest(&mut s, json!({}));
    let order = reply["order"].as_array().unwrap();
    let steps: Vec<Value> = order.iter().map(|x| json!([x["roles"][0], x["letters"][0], x["adds"], x["holds"]])).collect();
    let key = |id: u64| id.to_string();
    assert_eq!(steps, [json!([key(support), "A", 3, 3]), json!([key(centre), "B", 2, 5]), json!([key(pin), "C", 1, 6])], "{reply}");
    assert_eq!(reply["free"], json!({"slides": [], "turns": [], "text": "nothing stays free"}));
    // The halves are one bore: one datum, one size and one frame for both.
    let of_bore: Vec<String> = ids(&reply).into_iter().filter(|id| id.ends_with(&format!(":{centre}"))).collect();
    assert_eq!(of_bore, [format!("datum:{centre}"), format!("size:{centre}"), format!("perpendicularity:{centre}")]);
    assert_eq!(row(&reply, &format!("position:{pin}"))["datums"], json!([["A"], ["B"]]));

    run(&mut s, "annotation.role.clear", json!({"role": pin}));
    let reply = suggest(&mut s, json!({}));
    assert_eq!((reply["holds"].as_u64(), reply["free"]["slides"].as_array().unwrap().len()), (Some(5), 0), "{reply}");
    let turn = &reply["free"]["turns"][0];
    let near = |v: &Value, to: f64| (v.as_f64().unwrap() - to).abs() < 1e-6;
    assert!(near(&turn["point"][0], 20.0) && near(&turn["point"][1], 25.0) && near(&turn["axis"][2], 1.0), "{turn}");
    assert_eq!(reply["free"]["text"], "turns about Z through (20, 25, 2.5) mm", "{reply}");
}

/// #36625, second acceptance test: two seats on one axis make the common datum A-B, the shoulder is
/// the stop, the rest runs true about A-B. Another datum order changes the suggested frames, and a
/// preview that isn't accepted leaves nothing.
#[test]
fn a_shaft_has_a_common_axis_and_a_stop_and_another_datum_changes_what_is_suggested() {
    let (mut s, [one, two, stop, seal, groove]) = shaft_with_functions();
    let before = saved(&s);
    let reply = suggest(&mut s, json!({}));
    let order = &reply["order"];
    assert_eq!(order[0]["roles"], json!([one.to_string(), two.to_string()]), "{reply}");
    assert_eq!(
        (&order[0]["letters"], &order[0]["adds"], &order[1]["roles"], &order[1]["letters"], &order[1]["adds"]),
        (&json!(["A", "B"]), &json!(4), &json!([stop.to_string()]), &json!(["C"]), &json!(1))
    );
    // A shaft may turn about its own axis: that is said, not hidden.
    assert_eq!(reply["free"]["text"], "turns about Z through (0, 0, 52.5) mm", "{reply}");
    for of in [one, two, stop, seal, groove] {
        let frame = row(&reply, &format!("circular_runout:{of}"));
        assert_eq!((&frame["datums"], &frame["state"], &frame["open"]), (&json!([["A", "B"]]), &json!("needs_value"), &json!(["value"])), "{frame}");
    }
    let distance = row(&reply, &format!("distance:{groove}"));
    assert_eq!((&distance["kind"], &distance["state"]), (&json!("distance"), &json!("ready")), "{distance}");
    // The model has no surface texture: that is said with a way out, not left out.
    let finish = row(&reply, &format!("finish:{seal}"));
    assert!(finish["state"] == "not_available" && finish["remedy"].is_string(), "{finish}");

    // The first seat alone as the datum: every other frame names it, the second seat's too.
    let other = suggest(&mut s, json!({"order": [[one.to_string()], [stop.to_string()]]}));
    assert_eq!(row(&other, &format!("circular_runout:{seal}"))["datums"], json!([["A"]]));
    assert_eq!(row(&other, &format!("circular_runout:{two}"))["datums"], json!([["A"]]));
    assert!(!ids(&other).contains(&format!("circular_runout:{one}")), "a seat doesn't run true about itself: {other}");
    assert!(other["order"][1]["letters"] == json!(["B"]) && !ids(&other).contains(&format!("datum:{two}")));

    // Looking, and trying out, changes nothing.
    let pick = json!([{"id": format!("datum:{one}"), "letters": "A"}, {"id": format!("size:{one}")}]);
    let tried = run(&mut s, ACCEPT, json!({"accept": pick, "dry_run": true}));
    assert_eq!((tried["applied"].as_bool(), tried["created"].as_array().unwrap().len()), (Some(false), 2), "{tried}");
    assert_eq!((saved(&s), count(&s)), (before, (0, 0, 0)), "zero new annotations");
}

/// The whole shaft accepted: a common datum in every frame, all of it in one undo step, clean in
/// `annotation.check` and read back from STEP.
#[test]
fn an_accepted_shaft_passes_the_check_and_one_undo_takes_it_back() {
    let (mut s, [one, two, stop, seal, groove]) = shaft_with_functions();
    let before = saved(&s);
    let frame = |of: u64| json!({"id": format!("circular_runout:{of}"), "value_mm": 0.02, "source": "required"});
    let pick = json!([
        {"id": format!("datum:{one}"), "letters": "A"}, {"id": format!("datum:{two}"), "letters": "B"}, {"id": format!("datum:{stop}"), "letters": "C"},
        {"id": format!("size:{seal}"), "value_mm": 0.05, "source": "supplier"}, {"id": format!("distance:{groove}"), "value_mm": 0.1},
        frame(one), frame(two), frame(stop), frame(seal), frame(groove)
    ]);
    let made = accepted(&mut s, json!({"accept": pick}));
    assert_eq!((made["created"].as_array().unwrap().len(), made["planes"].as_array().unwrap().len()), (10, 2), "{made}");
    assert_eq!(count(&s), (3, 5, 2));
    let checked = run(&mut s, "annotation.check", json!({}));
    assert_eq!((&checked["findings"], checked.get("unchecked")), (&json!([]), None), "{checked}");
    let systems = run(&mut s, "annotation.datum_system.list", json!({}));
    assert_eq!(
        (systems["systems"].as_array().unwrap().len(), &systems["systems"][0]["datums"][0]["common"][0]["letters"]),
        (1, &json!("B")),
        "{systems}"
    );
    // Where each came from stays with its function.
    let roles = run(&mut s, "annotation.role.list", json!({}));
    let made_from = |id: u64| roles["roles"].as_array().unwrap().iter().find(|r| r["role"] == id).unwrap()["made"].clone();
    assert_eq!(
        made_from(seal).as_array().unwrap().iter().map(|m| json!([m["suggestion"], m["source"]])).collect::<Vec<_>>(),
        [json!(["size", "supplier"]), json!(["circular_runout", "required"])]
    );

    // Asked again, everything accepted is there, and nothing is suggested twice.
    let again = suggest(&mut s, json!({}));
    for id in made["created"].as_array().unwrap().iter().map(|c| c["suggestion"].as_str().unwrap()) {
        assert_eq!(row(&again, id)["state"], "present", "{id}: {}", row(&again, id));
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(saved(&s), before);
}

/// #36625, third acceptance test: a fit chosen on purpose stays with its function, an unknown load
/// leaves the fit open with the reason, and an annotation the model has is never changed. Only what
/// was confirmed is saved, opened again and exported.
#[test]
fn a_chosen_fit_an_unknown_load_and_existing_pmi_are_kept_apart() {
    let (mut s, [one, two, stop, seal, _]) = shaft_with_functions();
    let fit = json!({"fit": "k6", "source": "required", "why": "table of the bearing maker"});
    run(&mut s, "annotation.role.set", json!({"role": one, "set": {"fit": fit, "load": "rotating"}}));
    let reply = suggest(&mut s, json!({}));
    let (chosen, open) = (row(&reply, &format!("size:{one}")), row(&reply, &format!("size:{two}")));
    assert_eq!((&chosen["fit"], &chosen["open"]), (&fit, &json!([])));
    assert_eq!(open["open"], json!(["fit"]));
    assert!(open["open_reason"].as_str().unwrap().contains("load"), "{open}");
    assert!(open.get("fit").is_none(), "no fit is made up: {open}");

    // The model says something else about the seal: another datum, and another size on seat 2.
    let top = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    run(&mut s, "annotation.datum.add", json!({"plane": top, "controls": {"face": [0, 12.5, 60]}, "at": [30, 0], "letters": "D"}));
    let there = run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": top, "controls": {"face": [0, 8, 88]}, "at": [30, 20],
        "characteristic": "circular_runout", "tolerance_mm": 0.1, "datums": [{"letters": "D"}]}),
    )["id"]
        .as_u64()
        .unwrap();
    let frame = s.doc.annotations.frame(there).unwrap().1.clone();
    let reply = suggest(&mut s, json!({}));
    let runout = format!("circular_runout:{seal}");
    assert_eq!((&row(&reply, &runout)["state"], &row(&reply, &runout)["on_model"]["id"]), (&json!("conflict"), &json!(there)), "{reply}");
    let issue = reply["issues"].as_array().unwrap().iter().find(|i| i["suggestion"] == json!(runout)).unwrap();
    assert_eq!((&issue["code"], &issue["blocks"]), (&json!("conflict"), &json!(false)));
    assert_eq!(held_back(&mut s, json!({"accept": [{"id": runout, "value_mm": 0.02}]}))[0]["code"], "conflict");

    accepted(&mut s, json!({"accept": [{"id": format!("size:{one}")}, {"id": format!("datum:{stop}"), "letters": "C"}]}));
    assert_eq!(s.doc.annotations.frame(there).unwrap().1, &frame, "the model's own frame stays");

    // The fit goes along when the function moves to another seat, and is saved with its reason.
    run(&mut s, "annotation.role.clear", json!({"role": two}));
    let moved = run(&mut s, "annotation.role.set", json!({"role": one, "set": {"faces": [[0, 10, 70]]}}));
    assert_eq!((&moved["fit"], &moved["load"]), (&fit, &json!("rotating")), "{moved}");

    let dir = std::env::temp_dir().join(format!("solidcraft-suggest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (file, step) = (dir.join("Shaft.solidcraft").to_string_lossy().into_owned(), dir.join("Shaft.step").to_string_lossy().into_owned());
    run(&mut s, "file.save_as", json!({"path": file}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": file}));
    assert_eq!(back.doc.face_roles, s.doc.face_roles);
    assert_eq!(count(&back), (2, 1, 1), "only what was confirmed, and what was there");
    let out = run(&mut back, "file.export_step", json!({"path": step, "pmi": true}))["pmi"].clone();
    assert_eq!((&out["datums"], &out["tolerances"], &out["dimensions"]), (&json!(2), &json!(1), &json!(1)), "{out}");
    let text = std::fs::read_to_string(&step).unwrap();
    assert!(text.contains("LIMITS_AND_FITS('k','shaft','6','')"), "the chosen fit is exported");
    std::fs::remove_dir_all(&dir).ok();
}

/// A plate with four like bores and datums A and B on it: what C, the size of the second bore and
/// its position need of each other.
fn four_bores() -> (Session, [u64; 4]) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    for (n, at) in [[20, 15], [80, 15], [80, 45], [20, 45]].iter().enumerate() {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 4, "height": 12, "base": [at[0], at[1], -1], "axis": "Z", "operation": "cut", "targets": ["Plate"], "name": format!("Bore {n}")}),
        );
    }
    let support = role(&mut s, json!([50, 30, 0]), "support");
    let side = role(&mut s, json!([50, 0, 5]), "sliding_guide");
    let stop = role(&mut s, json!([0, 30, 5]), "stop");
    let bore = role(&mut s, json!([80, 19, 5]), "thread");
    let pick = json!([{"id": format!("datum:{support}"), "letters": "A"}, {"id": format!("datum:{side}"), "letters": "B"}]);
    accepted(&mut s, json!({"accept": pick}));
    (s, [support, side, stop, bore])
}

/// The three suggestions of the example, C with `letters`.
fn three(stop: u64, bore: u64, letters: &str) -> Value {
    json!([{"id": format!("datum:{stop}"), "letters": letters}, {"id": format!("size:{bore}")}, {"id": format!("position:{bore}"), "value_mm": 0.2}])
}

fn acts(issue: &Value) -> Vec<String> {
    issue["remedies"].as_array().unwrap().iter().map(|r| r["do"].as_str().unwrap().to_owned()).collect()
}

/// Without C the diameter can still be accepted. The position is held back with its three ways out,
/// and its datums are never shortened to A and B.
#[test]
fn a_position_without_its_datum_c_waits_for_a_decision() {
    let (mut s, [_, _, stop, bore]) = four_bores();
    let position = format!("position:{bore}");
    let reply = suggest(&mut s, json!({"accept": three(stop, bore, "C")}));
    assert_eq!(row(&reply, &position)["datums"], json!([["A"], ["B"], ["C"]]), "{reply}");
    assert_eq!(reply["issues"], json!([]));

    let without = json!([{"id": format!("size:{bore}")}, {"id": position, "value_mm": 0.2}]);
    let reply = suggest(&mut s, json!({"accept": without}));
    assert_eq!(row(&reply, &format!("size:{bore}"))["state"], "ready", "the diameter stays available");
    let [issue] = reply["issues"].as_array().unwrap().as_slice() else { panic!("{reply}") };
    assert_eq!((&issue["suggestion"], &issue["code"], &issue["blocks"]), (&json!(position), &json!("needs_datum"), &json!(true)));
    assert_eq!(acts(issue), ["restore", "omit"], "no datum of the model can stand in yet: {issue}");
    assert_eq!(issue["remedies"][0]["suggestion"], json!(format!("datum:{stop}")));
    assert_eq!(row(&reply, &position)["datums"], json!([["A"], ["B"], ["C"]]), "never shortened by itself");
    assert_eq!(held_back(&mut s, json!({"accept": without})), std::slice::from_ref(issue));

    // Another datum that holds as much can stand in, once it is on the model.
    let plane = s.doc.annotations.planes[0].id;
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [100, 30, 5]}, "at": [130, 0], "letters": "D"}));
    // One on the top holds nothing that A doesn't: it isn't offered.
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [50, 30, 10]}, "at": [130, 20], "letters": "E"}));
    let issue = held_back(&mut s, json!({"accept": without})).remove(0);
    assert_eq!(acts(&issue), ["restore", "bind", "omit"], "{issue}");
    let bind = &issue["remedies"][1];
    assert_eq!((&bind["letters"], &bind["datums"]), (&json!("D"), &json!([{"letters": "A"}, {"letters": "B"}, {"letters": "D"}])));
    let made = accepted(&mut s, json!({"accept": [{"id": format!("size:{bore}")}, {"id": position, "value_mm": 0.2, "datums": bind["datums"]}]}));
    let frame = made["created"][1]["id"].as_u64().unwrap();
    let frame = s.doc.annotations.frame(frame).unwrap().1.clone();
    assert_eq!(frame.datums.iter().map(|d| d.identifier.as_str()).collect::<Vec<_>>(), ["A", "B", "D"]);
    assert_eq!(frame.zone.value_mm, 0.2);
}

/// While the preview is open, C becomes another datum, and in another run the diameter is added by
/// hand: both are found again before anything is made.
#[test]
fn a_letter_or_a_size_taken_meanwhile_is_found_before_anything_is_made() {
    let (mut s, [_, _, stop, bore]) = four_bores();
    let plane = s.doc.annotations.planes[0].id;
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [100, 30, 5]}, "at": [130, 0], "letters": "C"}));
    let issues = held_back(&mut s, json!({"accept": three(stop, bore, "C")}));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!((&issues[0]["code"], acts(&issues[0])), (&json!("letter_taken"), vec!["letters".into(), "bind".into(), "omit".into()]), "{issues:?}");
    assert_eq!(issues[0]["remedies"][0]["letters"], "D");
    // The deliberate choice: the new datum gets other letters, and the position follows it.
    let made = accepted(&mut s, json!({"accept": three(stop, bore, "D")}));
    let frame = made["created"].as_array().unwrap().iter().find(|c| c["kind"] == "frame").unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.doc.annotations.frame(frame).unwrap().1.datums[2].identifier, "D");

    let (mut s, [_, _, stop, bore]) = four_bores();
    let top = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": top, "entities": [{"edge": [84, 15, 10], "body": "Plate"}], "type": "diameter", "text_at": [120, 15]}),
    );
    let issues = held_back(&mut s, json!({"accept": three(stop, bore, "C")}));
    assert_eq!((issues.len(), &issues[0]["code"], &issues[0]["suggestion"]), (1, &json!("duplicate"), &json!(format!("size:{bore}"))), "{issues:?}");
    // Without the second one, the position goes on the diameter that is there.
    let pick = json!([{"id": format!("datum:{stop}"), "letters": "C"}, {"id": format!("position:{bore}"), "value_mm": 0.2}]);
    accepted(&mut s, json!({"accept": pick}));
    assert_eq!(count(&s), (3, 1, 1), "one diameter, not two");
}

/// The valid part is one undo step. One that fails when it is made takes everything back, and a
/// place given to a label is kept.
#[test]
fn a_valid_part_is_one_step_and_a_failure_changes_nothing() {
    let (mut s, [support, _, stop, bore]) = four_bores();
    let before = saved(&s);
    let mut pick = three(stop, bore, "C");
    pick[2]["at"] = json!([150.5, 33.0]);
    pick[2]["source"] = json!("required");
    let made = accepted(&mut s, json!({"accept": pick}));
    let frame = made["created"].as_array().unwrap().iter().find(|c| c["kind"] == "frame").unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.doc.annotations.frame(frame).unwrap().1.at, [150.5, 33.0]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(saved(&s), before);

    // Datum A as a datum of its own flatness is fine; a frame naming a datum twice is refused when made.
    let twice =
        json!([{"id": format!("size:{bore}")}, {"id": format!("position:{bore}"), "value_mm": 0.2, "datums": [{"letters": "A"}, {"letters": "A"}]}]);
    let issues = held_back(&mut s, json!({"accept": twice}));
    assert_eq!((&issues[0]["code"], &issues[0]["suggestion"]), (&json!("refused"), &json!(format!("position:{bore}"))), "{issues:?}");
    for (bad, code) in [
        (json!([{"id": format!("flatness:{support}")}]), "needs_value"),
        (json!([{"id": format!("flatness:{support}"), "value_mm": 0}]), "bad_value"),
        (json!([{"id": format!("flatness:{support}"), "value_mm": -1}]), "bad_value"),
        (json!([{"id": format!("datum:{stop}")}]), "needs_letters"),
        (json!([{"id": format!("datum:{stop}"), "letters": "I"}]), "bad_value"),
        (json!([{"id": "position:999", "value_mm": 1}]), "unknown"),
        (json!([{"id": format!("size:{bore}")}, {"id": format!("size:{bore}")}]), "twice"),
        (json!([{"id": format!("datum:{support}"), "letters": "F"}]), "duplicate"),
        (json!([{"id": format!("datum:{stop}"), "letters": "C"}, {"id": format!("position:{bore}"), "value_mm": 0.2}]), "needs_size"),
    ] {
        let issues = held_back(&mut s, json!({"accept": bad}));
        assert!(issues.iter().any(|i| i["code"] == code), "{code}: {issues:?}");
        assert!(
            issues.iter().all(|i| i["remedies"].as_array().is_some_and(|r| !r.is_empty()) && i["reason"].as_str().is_some_and(|r| !r.is_empty())),
            "{issues:?}"
        );
    }
}

/// Functions the panel hasn't saved are suggested from, and saved with what is accepted; looked at
/// only, they leave nothing.
#[test]
fn a_draft_is_saved_only_with_what_is_accepted() {
    let mut s = plate();
    let draft = json!([
        {"key": "a", "set": {"faces": [BOTTOM], "function": "support"}},
        {"key": "b", "set": {"faces": [HALF], "function": "centring", "with_compatible": true}}
    ]);
    let reply = suggest(&mut s, json!({"draft": draft}));
    assert_eq!(reply["roles"].as_array().unwrap().iter().map(|r| r["saved"].as_bool().unwrap()).collect::<Vec<_>>(), [false, false]);
    assert!(ids(&reply).contains(&"datum:b".to_owned()) && s.doc.face_roles.is_empty());
    let pick = json!([{"id": "datum:a", "letters": "A"}, {"id": "flatness:a", "value_mm": 0.05}]);
    let made = accepted(&mut s, json!({"draft": draft, "accept": pick}));
    assert_eq!((made["roles"].as_array().unwrap().len(), s.doc.face_roles.len(), count(&s)), (2, 2, (1, 1, 0)));
    assert!(s.doc.face_roles.iter().all(|r| r.id > 0) && s.doc.face_roles[0].id != s.doc.face_roles[1].id);
    // A change to a saved one keeps its suggestions' ids.
    let support = s.doc.face_roles[0].id;
    let reply = suggest(&mut s, json!({"draft": [{"role": support, "set": {"function": "stop"}}]}));
    assert!(ids(&reply).contains(&format!("datum:{support}")), "{reply}");
    for (bad, why) in [
        (json!([{"set": {"faces": [BOTTOM], "function": "stop"}}]), "key"),
        (json!([{"key": "12", "set": {"faces": [BORE_2], "function": "stop"}}]), "key"),
        (json!([{"key": "x", "set": {"faces": [BORE_2]}}]), "function"),
        (json!([{"key": "x", "set": {"function": "stop"}}]), "faces"),
        (json!([{"role": 9999, "set": {}}]), "9999"),
    ] {
        let said = refused(&mut s, SUGGEST, json!({"draft": bad}));
        assert!(said.contains(why), "{said}");
    }
}

/// A budget is held against what is picked and what the model has. It warns and never blocks, and a
/// second order that holds as much is named, not chosen in silence.
#[test]
fn a_budget_warns_and_equal_supports_are_named_as_the_persons_choice() {
    let (mut s, [support, _, _, bore]) = four_bores();
    run(&mut s, "annotation.role.set", json!({"role": bore, "set": {"budget_mm": 0.15}}));
    let pick = json!([{"id": format!("size:{bore}"), "value_mm": 0.05}, {"id": format!("datum:{support}"), "letters": "A"}]);
    let reply = suggest(&mut s, json!({"accept": pick}));
    assert!(!reply["issues"].as_array().unwrap().iter().any(|i| i["code"] == "over_budget"), "0.1 of 0.15: {reply}");
    let position = json!({"id": format!("position:{bore}"), "value_mm": 0.1, "datums": [{"letters": "A"}, {"letters": "B"}]});
    let pick = json!([{"id": format!("size:{bore}"), "value_mm": 0.05}, position]);
    let reply = suggest(&mut s, json!({"accept": pick}));
    let issue = reply["issues"].as_array().unwrap().iter().find(|i| i["code"] == "over_budget").unwrap_or_else(|| panic!("{reply}"));
    assert!(issue["blocks"] == false && issue["reason"].as_str().unwrap().contains("take 0.2 mm together"), "{issue}");
    // What is said about lengths follows the design's unit; the numbers of a reply are mm.
    run(&mut s, "document.units", json!({"units": "in"}));
    let inches = suggest(&mut s, json!({"accept": pick}));
    let issue = inches["issues"].as_array().unwrap().iter().find(|i| i["code"] == "over_budget").unwrap_or_else(|| panic!("{inches}"));
    let said = issue["reason"].as_str().unwrap();
    assert!(said.contains("take 0.007874 in together") && said.contains("budget of 0.005906 in") && !said.contains("mm"), "{said}");
    run(&mut s, "document.units", json!({"units": "mm"}));
    // Tolerances that take the budget exactly are within it, though 0.1 + 0.2 is a hair above 0.3.
    run(&mut s, "annotation.role.set", json!({"role": bore, "set": {"budget_mm": 0.3}}));
    let mut exact = pick.clone();
    exact[1]["value_mm"] = json!(0.2);
    let reply = suggest(&mut s, json!({"accept": exact}));
    assert!(!reply["issues"].as_array().unwrap().iter().any(|i| i["code"] == "over_budget"), "{reply}");
    accepted(&mut s, json!({"accept": pick}));

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 40, "body_name": "Cube"}));
    let (a, b) = (role(&mut s, json!([20, 20, 0]), "support"), role(&mut s, json!([20, 0, 20]), "support"));
    let reply = suggest(&mut s, json!({}));
    let said = reply["ambiguities"][0].as_str().unwrap_or_else(|| panic!("{reply}"));
    assert!(said.contains(&a.to_string()) && said.contains(&b.to_string()) && said.contains("order"), "{said}");
    assert!(reply["alternatives"].as_array().unwrap().iter().any(|o| o["order"] == json!([[b.to_string()], [a.to_string()]])), "{reply}");
}

/// In a design in inches the places of what stays free are said in inches, each with the unit.
#[test]
fn places_are_said_in_the_unit_of_the_design() {
    let (mut s, [_, _, pin]) = plate_with_functions();
    run(&mut s, "annotation.role.clear", json!({"role": pin}));
    let mm = suggest(&mut s, json!({}));
    run(&mut s, "document.units", json!({"units": "in"}));
    let inches = suggest(&mut s, json!({}));
    assert_eq!(mm["free"]["turns"], inches["free"]["turns"], "the numbers of a reply are mm");
    assert_eq!(mm["free"]["text"], "turns about Z through (20, 25, 2.5) mm", "{mm}");
    assert_eq!(inches["free"]["text"], "turns about Z through (0.7874, 0.9843, 0.0984) in", "{inches}");
}

/// The same acceptance makes the same annotations in a design in mm and in one in inches: no value or
/// place is read in the design's unit on the way.
#[test]
fn accepting_makes_the_same_in_every_unit() {
    let made = |units: &str| {
        let (mut s, [_, _, stop, bore]) = four_bores();
        run(&mut s, "document.units", json!({"units": units}));
        // The same standard in both: by default it follows the unit.
        run(&mut s, "annotation.standard", json!({"standard": "iso"}));
        let pick = json!([
            {"id": format!("datum:{stop}"), "letters": "C"},
            {"id": format!("size:{bore}"), "value_mm": 0.0508},
            {"id": format!("position:{bore}"), "value_mm": 0.254},
        ]);
        accepted(&mut s, json!({"accept": pick}));
        s
    };
    let (mm, inches) = (made("mm"), made("in"));
    let deviation = |s: &Session| {
        let planes = &s.doc.annotations.planes;
        planes.iter().flat_map(|p| &p.sketch.constraints).find_map(|c| c.tolerance.clone()).unwrap_or_else(|| panic!("{planes:?}"))
    };
    let near = |v: f64| (v - 0.0508).abs() < 1e-12;
    for s in [&mm, &inches] {
        let found = deviation(s);
        assert!(matches!(found, DimensionTolerance::PlusMinus { plus, minus } if near(plus) && near(minus)), "{found:?}");
    }
    let shown = |s: &Session| {
        let of = |p: &solidcraft_doc::annotations::AnnotationPlane| {
            let texts: Vec<_> = p.sketch.constraints.iter().filter_map(|c| c.text).collect();
            let frames: Vec<_> = p.frames.iter().map(|f| (f.at, f.frame(standard_of(s, 0)))).collect();
            format!("{texts:?} {frames:?} {:?}", p.datums.iter().map(|d| d.at).collect::<Vec<_>>())
        };
        s.doc.annotations.planes.iter().map(of).collect::<Vec<_>>()
    };
    assert_eq!(shown(&mm), shown(&inches));
}

/// A function follows its body's name, goes along into a copy and an extracted part, and says so
/// when its face is gone. Clearing it leaves the annotations.
#[test]
fn a_function_follows_its_part_and_a_lost_face_is_said() {
    let (mut s, [support, centre, _]) = plate_with_functions();
    accepted(&mut s, json!({"accept": [{"id": format!("datum:{support}"), "letters": "A"}]}));
    run(&mut s, "body.rename", json!({"body": "Plate", "name": "Base"}));
    let listed = run(&mut s, "annotation.role.list", json!({}));
    assert!(listed["roles"].as_array().unwrap().iter().all(|r| r["status"] == "ok" && r["faces"][0]["body"] == "Base"), "{listed}");
    run(&mut s, "edit.undo", json!({}));

    // Bore 1 filled in again: its function is lost, the others still work.
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 10, "base": [20, 25, 0], "axis": "Z", "operation": "join", "targets": ["Plate"], "name": "Plug"}),
    );
    let listed = run(&mut s, "annotation.role.list", json!({}));
    let lost = listed["roles"].as_array().unwrap().iter().find(|r| r["role"] == centre).unwrap();
    assert!(lost["status"] == "lost" && lost["why"].is_string(), "{lost}");
    let reply = suggest(&mut s, json!({}));
    assert!(ids(&reply).iter().all(|id| !id.ends_with(&format!(":{centre}"))), "nothing for a lost one: {reply}");
    run(&mut s, "edit.undo", json!({}));

    let cleared = run(&mut s, "annotation.role.clear", json!({"role": support}));
    assert_eq!((cleared["kept"].as_array().unwrap().len(), count(&s)), (1, (1, 0, 0)), "{cleared}");
    refused(&mut s, "annotation.role.clear", json!({"role": support}));
}

/// The face of another part a function works with is named, kept when the function changes, and
/// saved. A point where the two parts touch is on both, so there the face is given by its index.
#[test]
fn a_mating_face_is_kept_with_its_function() {
    let mut s = Session::default();
    for (name, z) in [("Base", 0), ("Lid", 10)] {
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": name, "corner": [0, 0, z]}));
    }
    refused(&mut s, "annotation.role.set", json!({"set": {"faces": [[20, 10, 10]], "function": "support"}}));
    let flat = |body: &str, z: f64| {
        let doc = &s.doc;
        let level = |i: &usize| {
            let found = doc.face_reference(&s.model, &EdgePick::Index { body: body.into(), index: *i }, &[]).unwrap();
            let surface = doc.contact_face(&s.model, &found).unwrap().surface;
            matches!(surface, ContactSurface::Flat { point, normal } if (point.z - z).abs() < 1e-9 && normal.z.abs() > 0.9)
        };
        json!({"body": body, "index": (0..6).find(level).unwrap()})
    };
    let (top, under) = (flat("Base", 10.0), flat("Lid", 10.0));
    let made = run(&mut s, "annotation.role.set", json!({"set": {"faces": [top], "function": "support", "mates_with": under}}));
    assert_eq!((&made["faces"][0]["body"], &made["mates_with"]["body"]), (&json!("Base"), &json!("Lid")), "{made}");
    let role = made["role"].clone();
    let changed = run(&mut s, "annotation.role.set", json!({"role": role, "set": {"function": "seal", "faces": [[20, 10, 0]]}}));
    assert_eq!(changed["mates_with"], made["mates_with"], "{changed}");
    assert_eq!(suggest(&mut s, json!({}))["roles"][0]["mates_with"], made["mates_with"]);
    assert_eq!(serde_json::from_str::<solidcraft_doc::Document>(&saved(&s)).unwrap().face_roles, s.doc.face_roles);
}

/// A function can be left out to see what changes, and is taken away with the same step that makes
/// the rest.
#[test]
fn a_function_left_out_is_taken_away_only_on_accept() {
    let (mut s, [support, centre, pin]) = plate_with_functions();
    let reply = suggest(&mut s, json!({"clear": [pin]}));
    assert!(reply["holds"] == 5 && ids(&reply).iter().all(|id| !id.ends_with(&format!(":{pin}"))), "{reply}");
    accepted(&mut s, json!({"clear": [pin], "accept": [{"id": format!("datum:{support}"), "letters": "A"}]}));
    assert_eq!(s.doc.face_roles.iter().map(|r| r.id).collect::<Vec<_>>(), [support, centre]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((s.doc.face_roles.len(), count(&s)), (3, (0, 0, 0)));
    refused(&mut s, SUGGEST, json!({"clear": [pin + 1000]}));
}

/// A copied component gets its own functions, with where its own annotations came from.
#[test]
fn a_copied_component_has_its_own_functions() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Block"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Block"}));
    let set = json!({"component": part, "faces": [[20, 10, 0]], "function": "support"});
    let first = run(&mut s, "annotation.role.set", json!({"set": set}))["role"].as_u64().unwrap();
    let datum = json!([{"id": format!("datum:{first}"), "letters": "A"}]);
    let made = accepted(&mut s, json!({"component": part, "accept": datum}));
    run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}));
    assert_eq!(s.doc.face_roles.len(), 2, "{:?}", s.doc.face_roles);
    let copy = s.doc.face_roles[1].clone();
    assert!(copy.id != first && copy.component != part);
    let MadeOn::Datum(of_copy) = copy.made[0].on else { panic!("{copy:?}") };
    assert_ne!(json!(of_copy), made["created"][0]["id"]);
    assert_eq!(s.doc.annotations.datum(of_copy).unwrap().0.component, copy.component);
    let listed = run(&mut s, "annotation.role.list", json!({"component": copy.component}));
    assert_eq!((listed["roles"].as_array().unwrap().len(), &listed["roles"][0]["status"]), (1, &json!("ok")), "{listed}");
}

/// Hostile parameters are refused with a reason and never change the design.
#[test]
fn hostile_functions_and_orders_are_refused() {
    let (mut s, [support, centre, pin]) = plate_with_functions();
    let before = saved(&s);
    for bad in [
        json!({"set": {"faces": [[1e300, 0, 0]], "function": "stop"}}),
        json!({"set": {"faces": [], "function": "stop"}}),
        json!({"set": {"faces": [[40, 0, 5]]}}),
        json!({"set": {"faces": [[40, 0, 5]], "function": "stop", "component": 99}}),
        json!({"set": {"faces": [[40, 0, 5], [0, 25, 5]], "function": "stop"}}),
        json!({"set": {"faces": [[40, 0, 5]], "function": "stop", "budget_mm": -1}}),
        json!({"set": {"faces": [[40, 0, 5]], "function": "stop", "fit": {"fit": "H7; drop"}}}),
        json!({"set": {"faces": [[40, 0, 5]], "function": "glue"}}),
        json!({"role": 12345, "set": {}}),
    ] {
        refused(&mut s, "annotation.role.set", bad);
    }
    let key = |id: u64| id.to_string();
    for order in
        [json!([["nobody"]]), json!([[key(support)], [key(support)]]), json!([[]]), json!([[key(support)], [key(centre)], [key(pin)], [key(pin)]])]
    {
        refused(&mut s, SUGGEST, json!({"order": order}));
    }
    refused(&mut s, SUGGEST, json!({"component": 77}));
    refused(&mut s, SUGGEST, json!({"roles": [77]}));
    refused(&mut s, SUGGEST, json!({"plane": 77}));
    refused(&mut s, ACCEPT, json!({"accept": []}));
    assert_eq!(saved(&s), before);
}
