use serde_json::Value;
use solidcraft_derive::json;

use super::*;
use crate::schema::tests::{assert_keys, conforms, drawing_session};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn profile_settings_accept_ids_or_complete_validated_copies() {
    let profile = solidcraft_doc::drafting_profile::DraftingProfile::library().into_iter().find(|p| p.id == "asme_y14_5").unwrap();
    let profile = serde_json::to_value(profile).unwrap();
    assert_eq!(profile["trailing_zeros_outside_mm"], true);
    let union = input_schema_for::<ProfileParam>();
    let branches = union.as_value()["oneOf"].as_array().unwrap();
    assert_eq!(branches.len(), 2);
    assert_eq!(branches[1]["properties"]["general_tolerance"]["oneOf"][0]["const"], "none");
    for value in [json!({"profile":"iso_decimal_point"}), json!({"profile":profile})] {
        assert_eq!(branches.iter().filter(|branch| conforms(union.as_value(), branch, &value["profile"])).count(), 1);
        assert!(serde_json::from_value::<DrawingSetParams>(value).is_ok());
    }
    for value in [json!({"profile":null}), json!({"profile":"missing"}), json!({"profile":{}})] {
        assert!(serde_json::from_value::<DrawingSetParams>(value).is_err());
    }
}

/// A profile record names its weld symbols in the schema's own words, may leave them out as 0.73.0
/// saved it, and is refused with any other word, by the schema as by the command.
#[test]
fn a_profile_record_takes_the_schemas_weld_symbols() {
    let union = input_schema_for::<ProfileParam>();
    let record = &union.as_value()["oneOf"][1];
    assert_eq!(record["properties"]["weld_symbols"]["enum"], json!(["iso2553", "aws_a2_4"]));
    let mut profile = serde_json::to_value(solidcraft_doc::drafting_profile::DraftingProfile::default()).unwrap();
    let taken = |profile: &Value| (conforms(union.as_value(), record, profile), serde_json::from_value::<ProfileParam>(profile.clone()).is_ok());
    for (word, fits) in [(json!("iso2553"), true), (json!("aws_a2_4"), true), (json!("aws_a2_4_2020"), false), (Value::Null, false)] {
        profile["weld_symbols"] = word;
        assert_eq!(taken(&profile), (fits, fits), "{profile}");
    }
    profile.as_object_mut().unwrap().remove("weld_symbols");
    assert_eq!(taken(&profile), (true, true), "left out");
}

#[test]
fn schemas_and_the_key_check_agree() {
    let create = [
        "first_sheet_name",
        "first_sheet_paper",
        "font",
        "language",
        "line_group",
        "name",
        "omit_first_sheet_title_block",
        "projection",
        "reply",
        "source",
        "standard_views",
        "tangent_edges",
        "template",
        "text_height",
        "units",
    ];
    assert_keys(input_schema_for::<DrawingCreateParams>(), &create);
    assert_keys(input_schema_for::<DrawingOpenParams>(), &["drawing", "reply"]);
    let set = [
        "font",
        "fraction_denominator",
        "language",
        "length_format",
        "line_group",
        "name",
        "profile",
        "projection",
        "revision_numbering",
        "tangent_edges",
        "text_height",
        "units",
        "updates",
        "view_letters_reuse",
    ];
    assert_keys(input_schema_for::<DrawingSetParams>(), &set);
    assert_keys(input_schema_for::<TemplateListParams>(), &[]);
    assert_keys(input_schema_for::<TemplateApplyParams>(), &["dry_run", "template"]);
    assert_keys(input_schema_for::<TemplateSaveParams>(), &["path"]);
}

#[test]
fn drawing_short_reply_matches_its_schema_with_strict_parameters() {
    let (mut s, _) = drawing_session(ParamCheck::Strict);
    let schema = output_schema_for::<DrawingShortReply>();
    let made = s.execute("drawing.create", &json!({"name": "Short", "reply": "short"})).unwrap();
    assert!(conforms(schema.as_value(), schema.as_value(), &made), "{made}");
    s.execute("drawing.close", &json!({})).unwrap();
    let opened = s.execute("drawing.open", &json!({"drawing": made["id"], "reply": "short"})).unwrap();
    assert_eq!(opened, made);
    assert!(conforms(schema.as_value(), schema.as_value(), &opened), "{opened}");
}

/// A template saved as a file, then applied from it, matches the output schemas with no warnings
/// in warn mode; strict refuses a path that isn't a .json file as the command does.
#[test]
fn the_template_save_reply_matches_its_output_schema() {
    let (mut s, _) = drawing_session(ParamCheck::Warn);
    let folder = crate::tests::Folder::new("drawing-template-schema");
    let path = folder.path("shop.json");
    let saved = output_schema_for::<TemplateSaveResult>();
    let r = s.execute("drawing.template.save", &json!({"path": path})).unwrap();
    assert!(conforms(saved.as_value(), saved.as_value(), &r) && r.get("param_warnings").is_none(), "{r}");
    let path = r["path"].as_str().unwrap().to_string();
    let applied = output_schema_for::<TemplateApplyResult>();
    let r = s.execute("drawing.template.apply", &json!({"template": path, "dry_run": true})).unwrap();
    assert!(conforms(applied.as_value(), applied.as_value(), &r) && r.get("param_warnings").is_none(), "{r}");
    let error = |level| drawing_session(level).0.execute("drawing.template.save", &json!({"path": "shop.txt"})).err().map(|e| e.to_string());
    assert_eq!(error(ParamCheck::Strict), error(ParamCheck::Off));
}

/// A call that already fails gets the same error in strict as with the check off.
#[test]
fn strict_keeps_todays_errors() {
    let calls = [
        ("drawing.template.apply", json!({"template": "iso-b2-part"})),
        ("drawing.template.apply", json!({"template": ""})),
        ("drawing.create", json!({"units": 3})),
        ("drawing.create", json!({"units": "parsec"})),
        ("drawing.create", json!({"name": 7})),
        ("drawing.create", json!({"projection": "second"})),
        ("drawing.create", json!({"line_group": "0.6"})),
        ("drawing.create", json!({"font": "a.ttf"})),
        ("drawing.create", json!({"template": "iso-b2-part"})),
        ("drawing.set", json!({"updates": "later"})),
        ("drawing.set", json!({"line_group": null})),
        ("drawing.set", json!({"name": null})),
        ("drawing.set", json!({"language": "e"})),
        ("drawing.set", json!({"revision_numbering": {"start": 2}})),
        ("drawing.set", json!({"revision_numbering": {"begin": 1}})),
        ("drawing.sheet.add", json!({"line_group": "0.6"})),
        ("drawing.sheet.set", json!({"sheet": "Sheet 1", "line_group": "0.6"})),
    ];
    for (id, p) in calls {
        let error = |level| drawing_session(level).0.execute(id, &p).err().map(|e| e.to_string());
        let off = error(ParamCheck::Off);
        assert!(off.is_some(), "{id} {p} should fail today");
        assert_eq!(error(ParamCheck::Strict), off, "{id} {p}");
    }
}

/// `updates` belongs to `drawing.set`: a new drawing takes its template's, so `drawing.create` refuses
/// the key at every check level, adding no drawing and no undo step.
#[test]
fn create_refuses_the_set_only_updates_key() {
    for level in [ParamCheck::Off, ParamCheck::Strict] {
        let (mut s, _) = drawing_session(level);
        let (drawings, steps) = (s.doc.drawings.len(), s.undo.len());
        let e = s.execute("drawing.create", &json!({"updates": "deferred"})).unwrap_err().to_string();
        // Strict's contract check speaks first ("unknown key"), the schema reader otherwise ("unknown field").
        assert!(e.contains("unknown") && e.contains("`updates`"), "{level:?}: {e}");
        assert_eq!((s.doc.drawings.len(), s.undo.len()), (drawings, steps), "{level:?}: nothing changed");
    }
}

/// Every key `drawing.create` and `drawing.set` take, in one call each: no warnings in warn mode, so
/// the contracts take what the commands do.
#[test]
fn the_drawing_settings_contracts_take_every_key() {
    let (mut s, _) = drawing_session(ParamCheck::Warn);
    let set = json!({"name": "Plate 2", "language": "en-GB", "units": "in", "projection": "first", "updates": "deferred", "line_group": "0.7", "font": "", "revision_numbering": {"start": 0}});
    assert!(s.execute("drawing.set", &set).unwrap().get("param_warnings").is_none());
    s.execute("drawing.close", &json!({})).unwrap();
    let create = json!({"name": "Plate 3", "template": "iso-a4-part", "language": "de", "units": "follow_model", "projection": "third", "line_group": "1", "font": ""});
    assert!(s.execute("drawing.create", &create).unwrap().get("param_warnings").is_none());
}

/// Applying a template, as a dry run and for real, matches the output schema with no warnings in
/// warn mode.
#[test]
fn the_template_apply_reply_matches_its_output_schema() {
    let (mut s, _) = drawing_session(ParamCheck::Warn);
    let schema = output_schema_for::<TemplateApplyResult>();
    let schema = schema.as_value();
    for p in [json!({"template": "iso-a2-part", "dry_run": true}), json!({"template": "iso-a2-part"}), json!({"template": "iso-a2-part"})] {
        let r = s.execute("drawing.template.apply", &p).unwrap();
        assert!(conforms(schema, schema, &r) && r.get("param_warnings").is_none(), "{p}: {r} doesn't match {schema}");
    }
}

/// The list matches its output schema, with no warnings in warn mode; strict refuses a key it
/// doesn't take.
#[test]
fn the_template_list_matches_its_output_schema() {
    let (mut s, _) = drawing_session(ParamCheck::Warn);
    let schema = output_schema_for::<TemplateListResult>();
    let schema = schema.as_value();
    let r = s.execute("drawing.template.list", &json!({})).unwrap();
    assert!(conforms(schema, schema, &r) && r.get("param_warnings").is_none(), "{r} doesn't match {schema}");
    assert_eq!(r["templates"].as_array().map(Vec::len), Some(10));
    s.param_check = ParamCheck::Strict;
    assert!(s.execute("drawing.template.list", &json!({"kind": "part"})).is_err());
}
