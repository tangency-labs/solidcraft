//! Saved tolerance studies (#36587): the design file, its limits, and the parameters they read.

use serde_json::{Value, json};

use super::*;
use crate::ParamUser;
use crate::format::{FORMAT, format_string};

fn variable(name: &str, nominal: NominalSource) -> StudyVariable {
    StudyVariable { name: name.into(), nominal, lower: -0.25, upper: 0.5 }
}

/// Housing (parameter `span`) less insert (29.5) less lid (a drawing dimension).
fn study(id: u64) -> ToleranceStudy {
    let term = |name: &str, coefficient| StudyTerm { variable: name.into(), coefficient };
    ToleranceStudy {
        id: ObjectId::numbered(id),
        name: "Gap".into(),
        variables: vec![
            variable("Housing", NominalSource::Parameter("span".into())),
            variable("Insert", NominalSource::Value(29.5)),
            variable("Lid", NominalSource::DrawingDimension(DrawingDimensionSource { drawing: 11, dimension: 12, member: Some(1) })),
        ],
        closing_dimensions: vec![StudyClosing {
            name: "Play".into(),
            equation: StudyEquation::Linear { terms: vec![term("Housing", 1.0), term("Insert", -1.0), term("Lid", -1.0)] },
            requirement: Some(StudyRequirement { min: Some(0.0), max: None }),
        }],
        cases: Vec::new(),
    }
}

fn design() -> Document {
    let mut d = Document::new("Housing");
    d.set_param("span", "30 mm", Some("mm"), None).unwrap();
    d.tolerance_studies.push(study(40));
    d
}

fn saved(d: &Document) -> Value {
    serde_json::from_str(&d.to_json()).unwrap()
}

#[test]
fn a_study_is_saved_with_its_sources_and_opens_the_same() {
    let d = design();
    let file = saved(&d);
    assert_eq!(file["tolerance_studies"][0]["variables"][0]["nominal"], json!({"parameter": "span"}));
    let lid = &file["tolerance_studies"][0]["variables"][2]["nominal"]["drawing_dimension"];
    assert_eq!(lid, &json!({"drawing": crate::ids::encode(11), "dimension": crate::ids::encode(12), "member": 1}));
    let opened = Document::from_json(&d.to_json()).unwrap();
    assert_eq!(opened.tolerance_studies, d.tolerance_studies);
    assert!(opened.newer_file.is_none());
    // Its id is taken: nothing made after opening gets it, whatever the saved counter says.
    assert!(opened.item_id_used(40) && opened.next_item_id().unwrap() > 40);
}

#[test]
fn an_older_design_opens_unchanged_and_no_study_writes_nothing() {
    let mut older = saved(&Document::new("Plate"));
    assert!(older.get("tolerance_studies").is_none());
    // As a build without this change saved it.
    if let Some(pending) = older["format_pending"].as_array_mut() {
        pending.retain(|name| name != "tolerance-studies");
    }
    let opened = Document::from_json(&older.to_string()).unwrap();
    assert!(opened.tolerance_studies.is_empty() && opened.newer_file.is_none() && opened.load_warnings.is_empty());
    let again = saved(&opened);
    for (key, value) in older.as_object().unwrap().iter().filter(|(key, _)| *key != "format_pending" && *key != "format") {
        assert_eq!(&again[key], value, "{key}");
    }
}

/// A build that knows more kinds of equation or source saved the design: the studies stay out of the way
/// here, are named, and go back into the file as they were.
#[test]
fn a_newer_kind_of_equation_is_kept_as_the_file_had_it() {
    let mut file = saved(&design());
    file["format"] = json!(format_string(FORMAT + 1));
    file["tolerance_studies"][0]["closing_dimensions"][0]["equation"] = json!({"kind": "loop", "members": ["Housing"]});
    let studies = file["tolerance_studies"].clone();
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.tolerance_studies.is_empty());
    let newer = opened.newer_file.as_ref().unwrap();
    assert!(newer.not_understood.iter().any(|what| what.contains("tolerance_studies")), "{:?}", newer.not_understood);
    assert_eq!(saved(&opened)["tolerance_studies"], studies);
    // A field added to a row this build reads is kept too.
    let mut file = saved(&design());
    file["format"] = json!(format_string(FORMAT + 1));
    file["tolerance_studies"][0]["variables"][0]["process"] = json!("milled");
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(opened.tolerance_studies, design().tolerance_studies);
    assert_eq!(saved(&opened)["tolerance_studies"][0]["variables"][0]["process"], "milled");
}

#[test]
fn a_damaged_study_is_refused_with_its_row() {
    let base = saved(&design());
    let row = |pointer: &str, value: Value, why: &str| {
        let mut file = base.clone();
        *file.pointer_mut(&format!("/tolerance_studies{pointer}")).unwrap() = value;
        let error = Document::from_json(&file.to_string()).unwrap_err().to_string();
        assert!(error.contains(why), "{pointer}: {error}");
    };
    let first = base["tolerance_studies"][0].clone();
    row("", json!([first, first]), "tolerance_studies[1]: its id is used twice");
    row("", json!(vec![first.clone(); MAX_STUDIES + 1]), "at most 200 tolerance studies");
    row("/0/id", json!(0), "tolerance_studies[0]: its id");
    row("/0/name", json!(" "), "a study's name");
    row("/0/variables", json!([]), "`variables` must contain at least 1");
    row("/0/variables", json!(vec![first["variables"][0].clone(); 257]), "`variables` accepts at most 256");
    row("/0/closing_dimensions", json!(vec![first["closing_dimensions"][0].clone(); 65]), "`closing_dimensions` accepts at most 64");
    row("/0/variables/1/nominal", json!({"value": 1e9}), "variables[1] (`Insert`): `nominal`");
    row("/0/variables/0/nominal", json!({"parameter": ""}), "variables[0] (`Housing`): `parameter`");
    row("/0/variables/2/upper", json!(-1), "variables[2] (`Lid`): the lower limit");
    row("/0/variables/2/name", json!("Housing"), "variables[2] (`Housing`): variables[0] has the same name");
    row("/0/closing_dimensions/0/equation/terms/1/variable", json!("Insrt"), "terms[1]: the study has no variable `Insrt`");
    row("/0/closing_dimensions/0/equation/terms/1/coefficient", json!(1e300), "terms[1]: `coefficient`");
    row("/0/closing_dimensions/0/equation/terms", json!(vec![json!({"variable": "Lid", "coefficient": 1}); 257]), "at most 256");
    row("/0/closing_dimensions/0/requirement", json!({}), "`requirement`: give");
}

#[test]
fn the_study_to_evaluate_takes_the_values_given() {
    let resolved = study(1).study(&[30.0, 29.5, 0.25]).unwrap();
    // 30 - 29.5 - 0.25; at worst 29.75 - 30 - 0.75.
    let result = study::evaluate(&resolved).unwrap();
    assert_eq!((result[0].closing.nominal, result[0].closing.range.min), (0.25, -1.0));
    assert!(study(1).study(&[30.0]).is_err());
}

#[test]
fn a_parameter_a_study_reads_is_renamed_with_it_and_not_deleted_or_pruned() {
    let mut d = design();
    d.rename_param("span", "width").unwrap();
    assert_eq!(d.tolerance_studies[0].variables[0].nominal, NominalSource::Parameter("width".into()));
    assert_eq!(d.param_rename_from(&design()), Some(("span".into(), "width".into())));
    let users = d.param_users("width");
    assert_eq!(users, [ParamUser::ToleranceStudy { study: ObjectId::numbered(40), name: "Gap".into(), variable: "Housing".into() }]);
    let error = d.remove_param("width").unwrap_err().to_string();
    assert!(error.contains("tolerance study Gap (Housing)"), "{error}");
    d.params[0].model = true;
    d.prune_model_params();
    assert_eq!(d.params.len(), 1);
}

#[test]
fn a_study_change_is_told_apart_from_every_other() {
    let before = design();
    let mut after = before.clone();
    after.tolerance_studies.push(study(41));
    after.next_id += 1;
    assert!(after.differs_only_in_tolerance_studies(&before));
    after.set_param("span", "31 mm", None, None).unwrap();
    assert!(!after.differs_only_in_tolerance_studies(&before));
    let mut counted = before.clone();
    counted.next_id += 1;
    assert!(!counted.differs_only_in_tolerance_studies(&before) && counted != before);
}

#[test]
fn cases_are_saved_and_a_study_without_them_writes_none() {
    let mut d = design();
    assert!(saved(&d)["tolerance_studies"][0].get("cases").is_none());
    let pose = Pose::Joints(vec![crate::drawing_view::JointPose { joint: 5, values: vec![1.5] }].into());
    d.tolerance_studies[0].cases = vec![
        StudyCase { name: "Long".into(), configuration: Some(7), pose: Pose::Designed },
        StudyCase { name: "Open".into(), configuration: None, pose },
    ];
    let file = saved(&d);
    assert_eq!(
        file["tolerance_studies"][0]["cases"],
        json!([{"name": "Long", "configuration": 7}, {"name": "Open", "pose": {"joints": [{"joint": 5, "values": [1.5]}]}}])
    );
    assert_eq!(Document::from_json(&file.to_string()).unwrap().tolerance_studies, d.tolerance_studies);
    for (cases, why) in [
        (json!([{"name": "Long", "configuration": 7}, {"name": "Long", "configuration": 8}]), "cases[1] (`Long`): cases[0] has the same name"),
        (json!([{"name": "Same"}]), "cases[0] (`Same`): give `configuration`"),
        (json!([{"name": " ", "configuration": 7}]), "cases[0]: `name`"),
        (json!([{"name": "Open", "pose": {"joints": []}}]), "cases[0] (`Open`): a position sets at least one joint"),
        (json!((0..33).map(|i| json!({"name": format!("{i}"), "configuration": 7})).collect::<Vec<_>>()), "`cases` accepts at most 32"),
    ] {
        let mut file = file.clone();
        file["tolerance_studies"][0]["cases"] = cases;
        let error = Document::from_json(&file.to_string()).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
    }
}
