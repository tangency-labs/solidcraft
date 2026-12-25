//! Saved tolerance studies (#36587): the design file, its limits, and the parameters they read.

use serde_json::{Value, json};

use super::*;
use crate::ParamUser;
use crate::format::{FORMAT, format_string};

fn variable(id: &str, name: &str, nominal: NominalSource) -> StudyVariable {
    let limits = StudyLimits::Deviations { lower: "-0.25 mm".into(), upper: "0.5 mm".into() };
    StudyVariable { id: id.into(), name: name.into(), nominal, limits }
}

/// Housing (parameter `span`) less insert (29.5) less lid (a drawing dimension).
fn study(id: u64) -> ToleranceStudy {
    let term = |id: &str, factor| StudyTerm { variable: id.into(), factor };
    ToleranceStudy {
        id: ObjectId::numbered(id),
        name: "Gap".into(),
        variables: vec![
            variable("housing", "Housing", NominalSource::Expression("span".into())),
            variable("insert", "Insert", NominalSource::Expression("29.5 mm".into())),
            variable("lid", "Lid", NominalSource::DrawingDimension(DrawingDimensionSource { drawing: 11, dimension: 12, member: Some(1) })),
        ],
        measures: vec![StudyMeasure {
            id: "play".into(),
            name: "Play".into(),
            equation: StudyEquation::Linear(vec![term("housing", 1.0), term("insert", -1.0), term("lid", -1.0)]),
            requirement: Some(StudyRequirement { lower: Some("0 mm".into()), upper: None }),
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
    let d = design();
    let limits = json!({"deviations": {"lower": "-0.25 mm", "upper": "0.5 mm"}});
    let lid = json!({"drawing": crate::ids::encode(11), "dimension": crate::ids::encode(12), "member": 1});
    assert_eq!(
        saved(&d)["tolerance_studies"],
        json!([{
            "id": 40,
            "name": "Gap",
            "variables": [
                {"id": "housing", "name": "Housing", "nominal": {"expression": "span"}, "limits": limits},
                {"id": "insert", "name": "Insert", "nominal": {"expression": "29.5 mm"}, "limits": limits},
                {"id": "lid", "name": "Lid", "nominal": {"drawing_dimension": lid}, "limits": limits}
            ],
            "measures": [{
                "id": "play",
                "name": "Play",
                "equation": {"linear": [
                    {"variable": "housing", "factor": 1.0}, {"variable": "insert", "factor": -1.0}, {"variable": "lid", "factor": -1.0}
                ]},
                "requirement": {"lower": "0 mm"}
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
        ("/0/variables/0/nominal", json!({"annotation": 7})),
        ("/0/variables/0/limits", json!({"sizes": {"lower": "29 mm", "upper": "31 mm"}})),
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
    let many: Vec<Value> =
        (0..257).map(|i| json!({"id": format!("v{i}"), "name": format!("{i}"), "nominal": {"expression": "1 mm"}, "limits": "exact"})).collect();
    row("/0/variables", json!(many), "`variables` accepts at most 256");
    row("/0/variables/1/id", json!("housing"), "variables[1] (`Insert`): the id `housing` is used twice");
    row("/0/measures/0/id", json!("lid"), "closing_dimensions[0] (`Play`): the id `lid` is used twice");
    row("/0/variables/1/id", json!("a b"), "variables[1] (`Insert`): `id` must have");
    row("/0/variables/0/nominal", json!({"expression": " "}), "variables[0] (`Housing`): `nominal`");
    row("/0/variables/0/nominal", json!({"expression": "1".repeat(MAX_EXPRESSION + 1)}), "variables[0] (`Housing`): an expression has at most");
    row("/0/variables/2/limits/deviations/upper", json!("-1 mm"), "variables[2] (`Lid`): the lower limit");
    for bad in ["0.5", "span", "0.5 deg", "", "1e9 mm", "1/0 mm"] {
        row("/0/variables/2/limits/deviations/upper", json!(bad), "variables[2] (`Lid`): `");
    }
    row("/0/variables/2/name", json!("Housing"), "variables[2] (`Housing`): variables[0] has the same name");
    row("/0/measures/0/equation/linear/1/variable", json!("insrt"), "closing_dimensions[0] (`Play`): terms[1]: the study has no variable `insrt`");
    row("/0/measures/0/equation/linear/1/factor", json!(1e300), "terms[1]: `coefficient`");
    row("/0/measures/0/equation/linear", json!(vec![json!({"variable": "lid", "factor": 1}); 257]), "at most 256");
    row("/0/measures/0/requirement", json!({}), "`requirement`: give");
    row("/0/measures/0/requirement", json!({"lower": "1"}), "closing_dimensions[0] (`Play`): `requirement`: `1` must be a length");
}

#[test]
fn a_length_is_read_back_as_it_was_and_keeps_its_unit() {
    for mm in [0.0, -0.0, 0.1, -0.3, 1.0 / 3.0, 1e-7, 123_456_789.012_345_67, 30.000_000_000_000_004] {
        assert_eq!(length_mm(&length_text(mm)).unwrap(), mm, "{mm}");
    }
    assert_eq!((length_text(-0.0), length_mm("1 in").unwrap()), ("0 mm".into(), 25.4));
    let mut d = design();
    let before = d.tolerance_studies.clone();
    d.units = "in".into();
    assert_eq!(d.tolerance_studies[0].study(&[1.0, 1.0, 1.0]).unwrap(), before[0].study(&[1.0, 1.0, 1.0]).unwrap());
}

#[test]
fn a_new_rows_id_is_readable_and_free() {
    let taken: BTreeSet<String> = ["housing_span", "row", "housing_span_2"].map(String::from).into();
    assert_eq!(row_id("Housing span", &BTreeSet::new()), "housing_span");
    assert_eq!(row_id(" Housing-Span ", &taken), "housing_span_3");
    assert_eq!(row_id("\u{9593}\u{9699}", &taken), "row_2");
    for name in ["x".repeat(500), "\u{e9}".into(), "--".into()] {
        assert!(check_id(&row_id(&name, &taken), &mut BTreeSet::new()).is_ok(), "{name}");
    }
}

#[test]
fn the_study_to_evaluate_takes_the_sizes_given() {
    let resolved = study(1).study(&[30.0, 29.5, 0.25]).unwrap();
    // 30 - 29.5 - 0.25; at worst 29.75 - 30 - 0.75.
    let result = study::evaluate(&resolved).unwrap();
    assert_eq!((result[0].closing.nominal, result[0].closing.range.min), (0.25, -1.0));
    assert!(study(1).study(&[30.0]).is_err());
}

#[test]
fn a_parameter_a_study_reads_is_renamed_with_it_and_not_deleted() {
    let mut d = design();
    d.tolerance_studies[0].variables[1].nominal = NominalSource::Expression("span / 2 + 1 mm".into());
    let before = d.clone();
    d.rename_param("span", "width").unwrap();
    assert_eq!(d.tolerance_studies[0].variables[0].nominal, NominalSource::Expression("width".into()));
    assert_eq!(d.tolerance_studies[0].variables[1].nominal, NominalSource::Expression("width / 2 + 1 mm".into()));
    assert_eq!(d.param_rename_from(&before), Some(("span".into(), "width".into())));
    let user = |variable: &str| ParamUser::ToleranceStudy { study: ObjectId::numbered(40), name: "Gap".into(), variable: variable.into() };
    assert_eq!(d.param_users("width"), [user("Housing"), user("Insert")]);
    let error = d.remove_param("width").unwrap_err().to_string();
    assert!(error.contains("tolerance study Gap (Housing)"), "{error}");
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
    let tighter = StudyLimits::Deviations { lower: "-0.2 mm".into(), upper: "0.2 mm".into() };
    let pose = Pose::Joints(vec![crate::drawing_view::JointPose { joint: 5, values: vec![1.5] }].into());
    d.tolerance_studies[0].cases = vec![
        StudyCase {
            id: "tighter_insert".into(),
            name: "Tighter insert".into(),
            configuration: None,
            pose: Pose::Designed,
            changes: vec![CaseChange { variable: "insert".into(), nominal: None, limits: Some(tighter.clone()) }],
        },
        StudyCase { id: "long".into(), name: "Long, open".into(), configuration: Some(7), pose, changes: Vec::new() },
    ];
    let file = saved(&d);
    assert_eq!(
        file["tolerance_studies"][0]["cases"],
        json!([
            {
                "id": "tighter_insert",
                "name": "Tighter insert",
                "changes": [{"variable": "insert", "limits": {"deviations": {"lower": "-0.2 mm", "upper": "0.2 mm"}}}]
            },
            {"id": "long", "name": "Long, open", "configuration": 7, "pose": {"joints": [{"joint": 5, "values": [1.5]}]}}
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
        (json!([{"id": "a", "name": "Long"}, {"id": "b", "name": "Long"}]), "cases[1] (`Long`): cases[0] has the same name"),
        (one(json!({"id": "lid", "name": "Long"})), "cases[0] (`Long`): the id `lid` is used twice"),
        (one(json!({"id": "a", "name": " "})), "cases[0]: `name`"),
        (one(json!({"id": "a", "name": "Open", "pose": {"joints": []}})), "cases[0] (`Open`): a position sets at least one joint"),
        (one(json!({"id": "a", "name": "A", "changes": [{"variable": "gone", "limits": "exact"}]})), "changes[0]: the study has no variable `gone`"),
        (one(json!({"id": "a", "name": "A", "changes": [{"variable": "lid"}]})), "changes[0]: give variable `lid`"),
        (
            one(json!({"id": "a", "name": "A", "changes": [{"variable": "lid", "limits": "exact"}, {"variable": "lid", "limits": "exact"}]})),
            "changes[1]: variable `lid` is changed twice",
        ),
        (
            one(json!({"id": "a", "name": "A", "changes": [{"variable": "lid", "limits": {"deviations": {"lower": "1 mm", "upper": "0 mm"}}}]})),
            "cases[0] (`A`): variables[2] (`Lid`): the lower limit",
        ),
        (json!((0..65).map(|i| json!({"id": format!("c{i}"), "name": format!("{i}")})).collect::<Vec<_>>()), "`cases` accepts at most 64"),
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
        vec![StudyCase { id: "wide".into(), name: "Wide".into(), configuration: None, pose: Pose::Designed, changes: vec![change] }];
    d.rename_param("wide", "d1").unwrap();
    assert_eq!(d.tolerance_studies[0].cases[0].changes[0].nominal, Some(NominalSource::Expression("d1".into())));
    let error = d.remove_param("d1").unwrap_err().to_string();
    assert!(error.contains("tolerance study Gap (Housing, case Wide)"), "{error}");
    d.params.retain(|p| p.name != "d1");
    assert_eq!(d.next_d_name(), "d2");
}
