//! Saved tolerance studies (#36587): the design file, its limits, and the parameters they read.

use serde_json::{Value, json};

use super::*;
use crate::ParamUser;
use crate::format::{FORMAT, format_string};

fn variable(id: &str, name: Option<&str>, nominal: NominalSource) -> StudyVariable {
    let limits = StudyLimits::Deviations(LengthPair { lower: "-0.25 mm".into(), upper: "0.5 mm".into() });
    StudyVariable { id: id.into(), name: name.map(Into::into), nominal, limits }
}

/// Housing (parameter `span`) less insert (29.5) less lid (a drawing dimension).
fn study(id: u64) -> ToleranceStudy {
    let term = |id: &str, factor| StudyTerm { variable: id.into(), factor };
    ToleranceStudy {
        id: ObjectId::numbered(id),
        name: "Gap".into(),
        variables: vec![
            variable("housing", Some("Housing span"), NominalSource::Expression("span".into())),
            variable("insert", None, NominalSource::Expression("29.5 mm".into())),
            variable("lid", None, NominalSource::DrawingDimension(DrawingDimensionSource { drawing: 11, dimension: 12, member: Some(1) })),
        ],
        measures: vec![StudyMeasure {
            id: "play".into(),
            name: Some("Play".into()),
            equation: StudyEquation { linear: vec![term("housing", 1.0), term("insert", -1.0), term("lid", -1.0)], constant: None },
            requirement: Some(StudyRequirement { lower: Some("0 mm".into()), upper: None, target: None }),
            reading: None,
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

/// The whole record as a file has it: what later versions have to read.
#[test]
fn a_study_is_saved_with_its_ids_units_and_sources_and_opens_the_same() {
    let mut d = design();
    let v = &mut d.tolerance_studies[0].variables;
    v[1].limits = StudyLimits::Exact;
    v[2].limits = StudyLimits::Sizes(LengthPair { lower: "1 mm".into(), upper: "2 mm".into() });
    let m = &mut d.tolerance_studies[0].measures[0];
    m.equation.constant = Some("-1 mm".into());
    m.requirement = Some(StudyRequirement { lower: Some("0 mm".into()), upper: Some("1 mm".into()), target: Some("0.5 mm".into()) });
    m.reading = Some(StudyReading::Radial);
    let lid = json!({"drawing": crate::ids::encode(11), "dimension": crate::ids::encode(12), "member": 1});
    assert_eq!(
        saved(&d)["tolerance_studies"],
        json!([{
            "id": 40,
            "name": "Gap",
            "variables": [
                {
                    "id": "housing",
                    "name": "Housing span",
                    "nominal": {"expression": "span"},
                    "limits": {"deviations": {"lower": "-0.25 mm", "upper": "0.5 mm"}}
                },
                {"id": "insert", "nominal": {"expression": "29.5 mm"}, "limits": "exact"},
                {"id": "lid", "nominal": {"drawing_dimension": lid}, "limits": {"sizes": {"lower": "1 mm", "upper": "2 mm"}}}
            ],
            "measures": [{
                "id": "play",
                "name": "Play",
                "equation": {
                    "linear": [
                        {"variable": "housing", "factor": 1.0}, {"variable": "insert", "factor": -1.0}, {"variable": "lid", "factor": -1.0}
                    ],
                    "constant": "-1 mm"
                },
                "requirement": {"lower": "0 mm", "upper": "1 mm", "target": "0.5 mm"},
                "reading": "radial"
            }]
        }])
    );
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

/// A build that knows more kinds of equation, source or limits saved the design: the studies stay out of
/// the way here, are named, and go back into the file as they were.
#[test]
fn a_newer_kind_is_kept_as_the_file_had_it() {
    for (pointer, value) in [
        ("/0/measures/0/equation", json!({"loop": ["housing"]})),
        ("/0/measures/0/reading", json!("chordal")),
        ("/0/variables/0/nominal", json!({"annotation": 7})),
        ("/0/variables/0/limits", json!({"zone": 7})),
    ] {
        let mut file = saved(&design());
        file["format"] = json!(format_string(FORMAT + 1));
        *file.pointer_mut(&format!("/tolerance_studies{pointer}")).unwrap() = value;
        let studies = file["tolerance_studies"].clone();
        let opened = Document::from_json(&file.to_string()).unwrap();
        assert!(opened.tolerance_studies.is_empty());
        let newer = opened.newer_file.as_ref().unwrap();
        assert!(newer.not_understood.iter().any(|what| what.contains("tolerance_studies")), "{:?}", newer.not_understood);
        assert_eq!(saved(&opened)["tolerance_studies"], studies);
    }
    // A field added to a row this build reads is kept too.
    let mut file = saved(&design());
    file["format"] = json!(format_string(FORMAT + 1));
    file["tolerance_studies"][0]["variables"][0]["process"] = json!({"normal": {"std_dev": "0.1 mm"}});
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(opened.tolerance_studies, design().tolerance_studies);
    assert_eq!(saved(&opened)["tolerance_studies"], file["tolerance_studies"]);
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
    let many: Vec<Value> = (0..257).map(|i| json!({"id": format!("v{i}"), "nominal": {"expression": "1 mm"}, "limits": "exact"})).collect();
    row("/0/variables", json!(many), "`variables` accepts at most 256");
    row("/0/measures", json!([]), "`measures` must contain at least 1");
    row("/0/measures", json!(vec![first["measures"][0].clone(); 65]), "`measures` accepts at most 64");
    row("/0/variables/1/id", json!("housing"), "row 2 `housing`: another one has the id `housing`");
    row("/0/variables/1/id", json!(" "), "row 2: `id` must have 1 to 200");
    row("/0/variables/0/name", json!("insert"), "row 2 `insert`: another one has the same name");
    row("/0/variables/0/name", json!("x".repeat(201)), "`name` must have 1 to 200");
    let long = "1".repeat(MAX_EXPRESSION + 1);
    for bad in [" ", long.as_str()] {
        row("/0/variables/0/nominal/expression", json!(bad), "row 1 `Housing span`: a length is an expression");
        row("/0/variables/2/limits/deviations/upper", json!(bad), "row 3 `lid`: a length is an expression");
        row("/0/measures/0/requirement/lower", json!(bad), "measure `Play`: a length is an expression");
    }
    row("/0/measures/0/equation/linear/1/variable", json!("insrt"), "measure `Play`: row 2: variable `insrt` is not defined");
    row("/0/measures/0/equation/linear/1/factor", json!(0), "measure `Play`: row 2: the factor");
    row("/0/measures/0/equation/linear", json!([]), "measure `Play`: the equation must have at least 1");
    row("/0/measures/0/equation/linear", json!(vec![json!({"variable": "lid", "factor": 1}); 257]), "the equation accepts at most 256");
    row("/0/measures/0/requirement", json!({}), "measure `Play`: `requirement`: give");
}

#[test]
fn a_parameter_a_study_reads_is_renamed_with_it_and_not_deleted() {
    let mut d = design();
    d.tolerance_studies[0].variables[1].limits = StudyLimits::Deviations(LengthPair { lower: "0 mm".into(), upper: "span / 100".into() });
    d.tolerance_studies[0].measures[0].requirement = Some(StudyRequirement { upper: Some("0.1 * span + 1 mm".into()), ..Default::default() });
    let before = d.clone();
    d.rename_param("span", "width").unwrap();
    let texts: Vec<String> = d.tolerance_studies[0].texts().into_iter().map(|(_, text)| text.to_owned()).collect();
    assert_eq!(texts, ["width", "-0.25 mm", "0.5 mm", "29.5 mm", "0 mm", "width / 100", "-0.25 mm", "0.5 mm", "0.1 * width + 1 mm"]);
    assert_eq!(d.param_rename_from(&before), Some(("span".into(), "width".into())));
    let user = |row: &str| ParamUser::ToleranceStudy { study: ObjectId::numbered(40), name: "Gap".into(), row: row.into() };
    assert_eq!(d.param_users("width"), [user("Housing span"), user("insert"), user("Play")]);
    let error = d.remove_param("width").unwrap_err().to_string();
    assert!(error.contains("tolerance study Gap (Housing span)"), "{error}");
}

/// A feature's own parameter goes with its feature: the study does not keep it alive, and no new
/// dimension gets its name.
#[test]
fn a_model_parameter_a_study_reads_is_pruned_and_its_name_stays_reserved() {
    let mut d = design();
    d.params[0].model = true;
    d.tolerance_studies[0].variables[0].nominal = NominalSource::Expression("d1".into());
    d.prune_model_params();
    assert!(d.params.is_empty());
    assert_eq!(d.next_d_name(), "d2");
    let sketch = solidcraft_sketch::Sketch::new();
    let base = d.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    let extent = serde_json::from_value(json!({"distance": "5 mm"})).unwrap();
    let pad = crate::FeatureKind::Extrude {
        thin: None,
        sketch: crate::SketchId(base),
        profiles: crate::ProfileSel::All,
        extent,
        operation: crate::Operation::NewBody,
        targets: vec![],
        target_features: Vec::new(),
    };
    let pad = d.add_feature(pad, None).unwrap();
    d.name_feature_inputs(pad);
    let names = d.feature(pad).unwrap().param_names.clone();
    assert!(!names.is_empty() && names.iter().all(|n| n != "d1"), "{names:?}");
    d.feature_mut(pad).unwrap().param_names.clear();
    d.name_all_feature_inputs();
    assert_eq!(d.feature(pad).unwrap().param_names, names);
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

/// The concept's example: "Tighter insert" saves one change and follows the study in the rest.
#[test]
fn a_case_saves_only_what_differs() {
    let mut d = design();
    assert!(saved(&d)["tolerance_studies"][0].get("cases").is_none());
    let tighter = StudyLimits::Deviations(LengthPair { lower: "-0.2 mm".into(), upper: "0.2 mm".into() });
    let pose = Pose::Joints(vec![crate::drawing_view::JointPose { joint: 5, values: vec![1.5] }].into());
    d.tolerance_studies[0].cases = vec![
        StudyCase {
            id: "tighter".into(),
            name: Some("Tighter insert".into()),
            configuration: None,
            pose: Pose::Designed,
            changes: vec![CaseChange { variable: "insert".into(), nominal: None, limits: Some(tighter.clone()) }],
        },
        StudyCase { id: "long".into(), name: None, configuration: Some(7), pose, changes: Vec::new() },
    ];
    let file = saved(&d);
    assert_eq!(
        file["tolerance_studies"][0]["cases"],
        json!([
            {
                "id": "tighter",
                "name": "Tighter insert",
                "changes": [{"variable": "insert", "limits": {"deviations": {"lower": "-0.2 mm", "upper": "0.2 mm"}}}]
            },
            {"id": "long", "configuration": 7, "pose": {"joints": [{"joint": 5, "values": [1.5]}]}}
        ])
    );
    assert_eq!(Document::from_json(&file.to_string()).unwrap().tolerance_studies, d.tolerance_studies);
    let study = &d.tolerance_studies[0];
    let case = study.in_case(&study.cases[0]);
    assert_eq!(
        (&case.variables[0], &case.variables[1].limits, &case.variables[1].nominal),
        (&study.variables[0], &tighter, &study.variables[1].nominal)
    );

    let one = |case: Value| json!([case]);
    for (cases, why) in [
        (json!([{"id": "a", "name": "Long"}, {"id": "b", "name": "Long"}]), "case `Long`: another one has the same name"),
        (json!([{"id": "a"}, {"id": "a", "name": "Long"}]), "case `Long`: another one has the id `a`"),
        (one(json!({"id": " "})), "case 1: `id` must have"),
        (one(json!({"id": "a", "pose": {"joints": []}})), "case `a`: a position sets at least one joint"),
        (one(json!({"id": "a", "changes": [{"variable": "gone", "limits": "exact"}]})), "case `a`: change 1: variable `gone` is not defined"),
        (one(json!({"id": "a", "changes": [{"variable": "lid"}]})), "case `a`: change 1: give variable `lid`"),
        (
            one(json!({"id": "a", "changes": [{"variable": "lid", "limits": "exact"}, {"variable": "lid", "limits": "exact"}]})),
            "case `a`: change 2: variable `lid` is changed twice",
        ),
        (one(json!({"id": "a", "changes": [{"variable": "lid", "nominal": {"expression": " "}}]})), "case `a`: a length is an expression"),
        (json!((0..65).map(|i| json!({"id": format!("c{i}")})).collect::<Vec<_>>()), "`cases` accepts at most 64"),
    ] {
        let mut file = file.clone();
        file["tolerance_studies"][0]["cases"] = cases;
        let error = Document::from_json(&file.to_string()).unwrap_err().to_string();
        assert!(error.contains(why), "{why}: {error}");
    }
}

#[test]
fn a_parameter_a_case_reads_is_renamed_reserved_and_not_deleted() {
    let mut d = design();
    d.set_param("wide", "40 mm", Some("mm"), None).unwrap();
    let change = CaseChange { variable: "housing".into(), nominal: Some(NominalSource::Expression("wide".into())), limits: None };
    d.tolerance_studies[0].cases =
        vec![StudyCase { id: "wide".into(), name: None, configuration: None, pose: Pose::Designed, changes: vec![change] }];
    d.rename_param("wide", "d1").unwrap();
    assert_eq!(d.tolerance_studies[0].cases[0].changes[0].nominal, Some(NominalSource::Expression("d1".into())));
    let error = d.remove_param("d1").unwrap_err().to_string();
    assert!(error.contains("tolerance study Gap (case `wide`)"), "{error}");
    d.params.retain(|p| p.name != "d1");
    assert_eq!(d.next_d_name(), "d2");
}
