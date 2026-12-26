//! Personal Sheet Metal Rules (#9346): saved from one design's rule manager, offered by every
//! design's, and added to a design only by the manager's OK.

use serde_json::{Value, json};

use super::{INVALID_VALUES, Library, NUMBER_WITHOUT_UNIT, Rule};
use crate::dialogs::Kind;
use crate::dialogs_sheet::Sm;
use crate::scenario::Harness;
use solidcraft_engine::doc::sheet_library as library;

/// A design in `units` with the Sheet Metal Rules manager open and its Personal rules section
/// unfolded.
fn manager(units: &str) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    if units != "mm" {
        h.app.run("document.units", json!({ "units": units })).unwrap();
    }
    h.app.start("sheet.manage_rules");
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:section:sheet.personal_rules.title"}})).unwrap();
    h.frames(2);
    h
}

/// Another design whose profile has `library`.
fn manager_with(units: &str, library: &Library) -> Harness {
    let mut h = manager(units);
    h.app.preferences.personal_sheet_rules = library.clone();
    h.frames(2);
    h
}

fn sm(h: &mut Harness) -> &mut Sm {
    match &mut h.app.dialog.as_mut().expect("the rule manager is open").kind {
        Kind::Sheet(sm @ Sm::Rules { .. }) => sm,
        _ => panic!("expected the Sheet Metal Rules manager"),
    }
}

/// Type the manager's values in its field order: thickness, K factor, bend radius, relief width,
/// relief depth, corner relief, hem gap and flange gap.
fn type_values(h: &mut Harness, typed: [&str; 8]) {
    let Sm::Rules { values, .. } = sm(h) else { panic!() };
    *values = typed.iter().map(|v| v.to_string()).collect();
    h.frames(2);
}

/// Frames until the manager holds still: its preview computed (on a worker thread, so its
/// result lands after however many frames the machine takes) and the dialog done scrolling a
/// refusal that preview reports into view. A click aimed where a button was before that moves
/// lands on whatever scrolled under it (#19472).
fn settle_manager(h: &mut Harness) {
    let began = std::time::Instant::now();
    while h.app.preview.busy && began.elapsed() < std::time::Duration::from_secs(60) {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let at = || crate::scenario::handle_at("dialog:sheet.personal_rules:save");
    let mut last = None;
    for _ in 0..240 {
        h.frame();
        let now = at();
        if now.is_some() && now == last {
            return;
        }
        last = now;
    }
}

fn save_personal(h: &mut Harness, name: &str) {
    settle_manager(h);
    h.step(&json!({"widget":"Save new"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:sheet.personal_rules.name"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":name})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.frames(2);
}

fn choose_personal(h: &mut Harness, name: &str) {
    h.step(&json!({"click":{"handle":"dialog:sheet.personal_rules.rule"}})).unwrap();
    h.step(&json!({"click":{"handle":format!("dialog:sheet.personal_rules.rule:{name}")}})).unwrap();
    h.frames(2);
}

/// What the manager's OK runs now.
fn ok_commands(h: &Harness) -> Vec<(String, Value)> {
    crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()
}

fn library_json(h: &Harness) -> Value {
    serde_json::to_value(&h.app.preferences.personal_sheet_rules).unwrap()
}

fn row(name: &str) -> Value {
    json!({"name":name,"thickness":"2 mm","k_factor":"0.44","bend_radius":"Thickness","relief_width":"Thickness",
        "relief_depth":"Thickness * 0.5","corner_relief":"Thickness * 4.0","corner_relief_shape":"notch","hem_gap":"0.01 mm",
        "gap":"Thickness","angle_display":"bend"})
}

#[test]
fn a_personal_rule_saved_in_one_design_is_added_to_another_by_ok() {
    let mut h = manager("mm");
    type_values(&mut h, ["1.6", "0.42", "1.6", "Thickness", "Thickness * 0.5", "Thickness * 4.0", "0.01", "Thickness"]);
    save_personal(&mut h, "CRS 1.6");
    // Bare numbers are saved with the design's unit; expressions as written.
    assert_eq!(
        library_json(&h),
        json!([{"name":"CRS 1.6","thickness":"1.6 mm","k_factor":"0.42","bend_radius":"1.6 mm","relief_width":"Thickness",
            "relief_depth":"Thickness * 0.5","corner_relief":"Thickness * 4.0","corner_relief_shape":"notch","hem_gap":"0.01 mm",
            "gap":"Thickness","angle_display":"bend"}])
    );
    assert!(h.app.session.doc.sheet.rules.is_empty(), "saving a personal rule is a preference, not a design change");

    let mut other = manager_with("mm", &h.app.preferences.personal_sheet_rules);
    let before = serde_json::to_value(&*other.app.session.doc).unwrap();
    choose_personal(&mut other, "CRS 1.6");
    assert_eq!(serde_json::to_value(&*other.app.session.doc).unwrap(), before, "picking a personal rule changes nothing in the design");
    assert_eq!(
        ok_commands(&other),
        vec![(
            "sheet.manage_rules".to_string(),
            json!({"name":"CRS 1.6","active":true,"thickness":"1.6 mm","k_factor":"0.42","bend_radius":"1.6 mm","relief_width":"Thickness",
                "relief_depth":"Thickness * 0.5","corner_relief":"Thickness * 4.0","hem_gap":"0.01 mm","gap":"Thickness",
                "corner_relief_shape":"notch","bend_relief_shape":"rectangular","unfold_method":"k_factor"})
        )]
    );
    other.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    other.frames(4);
    let doc = &other.app.session.doc;
    assert_eq!(doc.sheet.active.as_deref(), Some("CRS 1.6"));
    let rule = doc.sheet.rules.iter().find(|r| r.name == "CRS 1.6").expect("OK adds the rule to the design");
    assert_eq!((rule.thickness.as_str(), rule.k_factor.as_str(), rule.bend_radius.as_str()), ("1.6 mm", "0.42", "1.6 mm"));
}

#[test]
fn a_personal_rule_keeps_its_bend_deduction_and_its_unit() {
    let mut h = manager("in");
    // 16 gauge: T 0.0625 in, R 0.0625 in, a chart's BD90 0.11 in.
    type_values(&mut h, ["0.0625", "0.44", "Thickness", "Thickness", "Thickness * 0.5", "Thickness * 4.0", "0.01", "Thickness"]);
    if let Sm::Rules { unfold, values, .. } = sm(&mut h) {
        *unfold = 1;
        values.push("0.11".into());
    }
    h.frames(2);
    save_personal(&mut h, "16 ga chart");
    let saved = library_json(&h);
    assert_eq!((&saved[0]["unfold_method"], &saved[0]["unfold_value"]), (&json!("deduction"), &json!("0.11 in")), "{saved}");
    // A K-factor rule is saved as before the setting existed, so an older version recalls it.
    assert!(row("Old").get("unfold_method").is_none());
    let old: Rule = serde_json::from_value(row("Old")).unwrap();
    assert_eq!((old.unfold_method.as_str(), old.unfold_value.as_str()), ("k_factor", ""));
    assert!(serde_json::to_value(&old).unwrap().get("unfold_method").is_none());

    let mut mm = manager_with("mm", &h.app.preferences.personal_sheet_rules);
    choose_personal(&mut mm, "16 ga chart");
    match sm(&mut mm) {
        Sm::Rules { unfold, values, .. } => assert_eq!((*unfold, values.last().map(String::as_str)), (1, Some("0.11 in"))),
        _ => panic!(),
    }
    mm.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    mm.frames(4);
    let doc = &mm.app.session.doc;
    let (vals, _) = doc.param_values();
    let values = doc.rule_values(&vals, &doc.sheet_rule(Some("16 ga chart"))).unwrap();
    // In mm: T = R = 1.5875, BD90 = 2.794, BA90 = 2·3.175 − 2.794 = 3.556, K = (3.556/(π/2) − 1.5875)/1.5875.
    let k = (3.556 / std::f64::consts::FRAC_PI_2 - 1.5875) / 1.5875;
    assert!((values.k_factor - k).abs() < 1e-9, "K {} vs {k}", values.k_factor);
}

/// Every version on a computer shares the personal rules, and 0.72 and older skip a rule that doesn't
/// say how bend notes read their angles. That is the design's setting now, so a rule is saved with
/// their default, and what a saved rule says is neither read nor taken for a newer version's value.
#[test]
fn a_personal_rule_is_saved_so_that_older_versions_still_read_it() {
    let mut without = row("Shop");
    without.as_object_mut().unwrap().remove("angle_display");
    for says in [None, Some(json!("bend")), Some(json!("included")), Some(json!(null))] {
        let mut saved = without.clone();
        if let Some(says) = &says {
            saved["angle_display"] = says.clone();
        }
        let library: Library = serde_json::from_value(json!([saved])).unwrap();
        assert!(library.0[0].unknown.is_empty(), "{says:?}");
        assert_eq!(serde_json::to_value(&library).unwrap(), json!([row("Shop")]), "{says:?}");
        let mut h = manager("mm");
        let doc = h.app.session.doc.clone();
        assert_eq!(library.0[0].recall(sm(&mut h), &doc), Ok(()), "{says:?}");
    }
    let text = serde_json::to_string(&serde_json::from_value::<Library>(json!([without])).unwrap()).unwrap();
    assert!(text.contains(r#""angle_display":"bend""#), "{text}");
}

#[test]
fn a_personal_rule_keeps_its_size_between_inch_and_millimetre_designs() {
    let mut h = manager("in");
    type_values(&mut h, ["0.0625", "0.44", "Thickness", "Thickness", "Thickness * 0.5", "(1 + 1) / 8", "0.01", "Thickness"]);
    save_personal(&mut h, "16 ga");
    let saved = library_json(&h);
    assert_eq!(saved[0]["thickness"], "0.0625 in");
    assert_eq!(saved[0]["corner_relief"], "((1 + 1) / 8) * 1 in", "an expression without a unit is read in the design's");
    assert_eq!(saved[0]["bend_radius"], "Thickness");

    let mut mm = manager_with("mm", &h.app.preferences.personal_sheet_rules);
    choose_personal(&mut mm, "16 ga");
    mm.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    mm.frames(4);
    let doc = &mm.app.session.doc;
    let (vals, _) = doc.param_values();
    let values = doc.rule_values(&vals, &doc.sheet_rule(Some("16 ga"))).unwrap();
    // 1/16 in and 1/4 in, whatever the design's unit.
    assert!((values.thickness - 1.5875).abs() < 1e-9, "thickness {}", values.thickness);
    assert!((values.bend_radius - 1.5875).abs() < 1e-9, "bend radius {}", values.bend_radius);
    assert!((values.corner_relief - 6.35).abs() < 1e-9, "corner relief {}", values.corner_relief);
}

/// A number added to a length keeps the unit it was typed in (#39398): `Thickness + 0.02` from an
/// inch design is 0.02 in more in a millimetre design too, and the same through a rule pack.
#[test]
fn a_personal_rule_keeps_a_number_added_to_a_length_between_inch_and_millimetre_designs() {
    // 0.06 in and 0.02 in are 2.032 mm; 1.5 mm and 0.5 mm are 2 mm.
    for (from, to, thickness, radius, saved, want) in
        [("in", "mm", "0.06", "Thickness + 0.02", "Thickness + 0.02 in", 2.032), ("mm", "in", "1.5", "Thickness + 0.5", "Thickness + 0.5 mm", 2.0)]
    {
        let mut h = manager(from);
        type_values(&mut h, [thickness, "0.44", radius, "Thickness", "Thickness * 0.5", "Thickness * 4.0", "0.01", "Thickness"]);
        save_personal(&mut h, "Shop");
        assert_eq!(library_json(&h)[0]["bend_radius"], saved);
        assert_eq!(library_json(&h)[0]["relief_depth"], "Thickness * 0.5", "a factor is no length");

        let mut other = manager_with(to, &h.app.preferences.personal_sheet_rules);
        choose_personal(&mut other, "Shop");
        other.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        other.frames(4);
        let doc = &other.app.session.doc;
        let radius = doc.rule_values(&doc.param_values().0, &doc.sheet_rule(Some("Shop"))).unwrap().bend_radius;
        assert!((radius - want).abs() < 1e-9, "{from} to {to}: {radius}");

        let (rules, _) = h.app.preferences.personal_sheet_rules.sheet_rules();
        let pack = library::RulePack { rules: rules.into_iter().filter_map(library::PackRule::of).collect(), ..Default::default() };
        for text in [library::write_json(&pack), library::write_csv(&pack)] {
            let back = library::read(text.as_bytes()).unwrap().pack;
            assert_eq!((back.rules.len(), back.rules[0].rule.bend_radius.as_str()), (1, saved));
            assert!(back.rules[0].lengths_without_a_unit().is_empty());
        }
    }
}

/// A design's rule keeps the unit it was typed in when the design's unit changes, so a personal
/// rule saved from it reads its numbers in that unit, not in the design's new one.
#[test]
fn a_personal_rule_saved_from_a_rule_in_another_unit_reads_that_unit() {
    let mut h = manager("mm");
    h.app.session.execute("sheet.manage_rules", &json!({"name":"Shop","thickness":"1.5 mm","bend_radius":"Thickness + 0.5","active":true})).unwrap();
    h.app.run("document.units", json!({ "units": "in" })).unwrap();
    h.app.start("sheet.manage_rules");
    h.frames(4);
    let doc = h.app.session.doc.clone();
    assert_eq!(Rule::capture(sm(&mut h), "Mine", &doc).unwrap().bend_radius, "Thickness + 0.5 mm");
    // Typed now, it is in inches.
    let Sm::Rules { values, .. } = sm(&mut h) else { panic!() };
    values[2] = "Thickness + 0.25".into();
    assert_eq!(Rule::capture(sm(&mut h), "Mine", &doc).unwrap().bend_radius, "Thickness + 0.25 in");
}

#[test]
fn a_personal_rule_updates_the_design_rule_of_the_same_name() {
    let mut h = manager("mm");
    type_values(&mut h, ["3", "0.4", "4.5", "Thickness", "Thickness * 0.5", "Thickness * 4.0", "0.01", "Thickness"]);
    save_personal(&mut h, "Shop 3 mm");
    h.app.dialog = None;
    h.frames(2);
    h.app.session.execute("sheet.manage_rules", &json!({"name":"Shop 3 mm","thickness":"2 mm","k_factor":0.5,"active":true})).unwrap();
    h.app.session.execute("sheet.manage_rules", &json!({"name":"Other","thickness":"1 mm","active":true})).unwrap();
    h.app.start("sheet.manage_rules");
    h.frames(4);
    choose_personal(&mut h, "Shop 3 mm");
    let Sm::Rules { pick, active, .. } = sm(&mut h) else { panic!() };
    assert_eq!((*pick, *active), (0, false), "the design's own rule of that name, still not its active rule");
    let commands = ok_commands(&h);
    assert_eq!(
        [&commands[0].1["name"], &commands[0].1["thickness"], &commands[0].1["k_factor"], &commands[0].1["bend_radius"], &commands[0].1["active"]],
        [&json!("Shop 3 mm"), &json!("3 mm"), &json!("0.4"), &json!("4.5 mm"), &json!(false)]
    );
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.frames(4);
    let doc = &h.app.session.doc;
    assert_eq!(doc.sheet.rules.len(), 2, "updated in place, not added again");
    assert_eq!(doc.sheet_rule(Some("Shop 3 mm")).thickness, "3 mm");
    assert_eq!(doc.sheet.active.as_deref(), Some("Other"));
}

#[test]
fn the_save_icon_rename_and_delete_change_only_the_personal_library() {
    let mut h = manager("mm");
    save_personal(&mut h, "Steel 2.5");
    assert_eq!(library_json(&h)[0]["thickness"], "2.5 mm");
    let Sm::Rules { values, .. } = sm(&mut h) else { panic!() };
    values[0] = "3 mm".into();
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:sheet.personal_rules:overwrite"}})).unwrap();
    h.frames(2);
    assert_eq!(library_json(&h)[0]["thickness"], "3 mm", "the save icon overwrites the selected personal rule");
    h.step(&json!({"widget":"Rename"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:sheet.personal_rules.name"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"Steel 3"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.frames(2);
    assert_eq!(library_json(&h)[0]["name"], "Steel 3");
    h.step(&json!({"widget":"Delete"})).unwrap();
    h.frames(1);
    h.step(&json!({"widget":"Confirm delete"})).unwrap();
    h.frames(2);
    assert_eq!(library_json(&h), json!([]));
    assert!(h.app.session.doc.sheet.rules.is_empty(), "the design never changed");
}

#[test]
fn saving_refuses_a_rule_the_design_could_not_use() {
    let mut h = manager("mm");
    let doc = h.app.session.doc.clone();
    // A K factor past 1, an empty thickness, a definition and an unknown parameter.
    for (index, text) in [(1, "1.5"), (0, ""), (0, "T = 2"), (2, "Missing * 2")] {
        let Sm::Rules { values, .. } = sm(&mut h) else { panic!() };
        let kept = std::mem::replace(&mut values[index], text.into());
        assert_eq!(Rule::capture(sm(&mut h), "Bad", &doc), Err(INVALID_VALUES), "{text:?}");
        let Sm::Rules { values, .. } = sm(&mut h) else { panic!() };
        values[index] = kept;
    }
    assert!(Rule::capture(sm(&mut h), "Good", &doc).is_ok());
    // A number whose unit can't be written after it for the person.
    let Sm::Rules { values, .. } = sm(&mut h) else { panic!() };
    let kept = values[2].clone();
    for (radius, want) in [
        ("max(Thickness, 1)", Err(NUMBER_WITHOUT_UNIT)),
        ("(Thickness + 0.02) / Thickness", Err(NUMBER_WITHOUT_UNIT)),
        ("(Thickness + 0.02 mm) / Thickness", Ok("((Thickness + 0.02 mm) / Thickness) * 1 mm")),
    ] {
        let Sm::Rules { values, .. } = sm(&mut h) else { panic!() };
        values[2] = radius.into();
        assert_eq!(Rule::capture(sm(&mut h), "Radius", &doc).map(|rule| rule.bend_radius), want.map(String::from), "{radius}");
    }
    let Sm::Rules { values, .. } = sm(&mut h) else { panic!() };
    values[2] = kept;
    values[1] = "1.5".into();
    h.frames(1);
    save_personal(&mut h, "Bad K");
    assert_eq!(library_json(&h), json!([]), "nothing is saved while the prompt reports the error");
    assert!(personal_sheet_rules_prompt_open(&h));
}

fn personal_sheet_rules_prompt_open(h: &Harness) -> bool {
    super::name_prompt_open(h.app.dialog.as_ref())
}

#[test]
fn malformed_rows_are_dropped_and_a_newer_versions_values_are_kept_but_never_recalled() {
    let mut bad_shape = row("Bad shape");
    bad_shape["corner_relief_shape"] = json!("hexagon");
    let mut empty = row("Empty");
    empty["thickness"] = json!(" ");
    let mut newer = row("Newer");
    newer["unfold"] = json!("bend table");
    let rows = json!([null, row("Shop"), bad_shape, empty, row(" padded "), row("SHOP"), {"name":"incomplete"}, newer]);
    let mut library: Library = serde_json::from_value(rows).unwrap();
    assert_eq!(library.0.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Shop", "Newer"]);
    assert_eq!(serde_json::to_value(&library).unwrap()[1]["unfold"], "bend table", "a newer version's value survives");
    let many: Vec<_> = (0..100).map(|i| row(&format!("Rule {i}"))).collect();
    assert_eq!(serde_json::from_value::<Library>(json!(many)).unwrap().0.len(), 64);
    library.rename("Newer", "Newer rule").unwrap();
    assert_eq!(serde_json::to_value(&library).unwrap()[1]["unfold"], "bend table", "renaming keeps it too");
    assert_eq!(library.rename("Newer rule", "shop"), Err("sheet.personal_rules.name_exists"));
    assert_eq!(library.rename("Newer rule", " "), Err("sheet.personal_rules.invalid_name"));

    let mut h = manager("mm");
    let doc = h.app.session.doc.clone();
    let before = format!("{:?}", sm(&mut h));
    let newer = library.0[1].clone();
    assert_eq!(newer.recall(sm(&mut h), &doc), Err("sheet.personal_rules.unsupported"));
    assert_eq!(format!("{:?}", sm(&mut h)), before, "a refused recall leaves the manager as it was");
    assert_eq!(library.overwrite("Newer rule", sm(&mut h), &doc), Err("sheet.personal_rules.unsupported"));
}
