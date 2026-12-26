use super::*;
use serde_json::json;

fn card(data: Value) -> Value {
    json!({"schema_version":1,"designation":"Original synthetic fixture","family":"wood",
        "sources":[{"id":"test","title":"Analytic synthetic data, not a material specification","kind":"illustrative","license":"MIT OR Apache-2.0"}],
        "properties":[{"data":data,"source_id":"test"}]})
}
fn isotropic(e: f64, nu: f64) -> Value {
    json!({"kind":"elasticity","model":{"symmetry":"isotropic","young_modulus_pa":e,"poisson_ratio":nu}})
}
fn orthotropic(e: [f64; 3], nu: [f64; 3]) -> Value {
    json!({"kind":"elasticity","model":{"symmetry":"orthotropic","axes":"wood_lrt",
        "young_moduli_pa":e,"shear_moduli_pa":[4e9,4e9,4e9],"poisson_ratios":nu}})
}

/// A schema 1 card saves the bytes it saved before card schema 2. Library revisions and linked
/// bodies' material fingerprints hash these bytes, so they must not move.
#[test]
fn a_version_1_card_keeps_its_exact_bytes() {
    let mut value = card(json!({"kind":"density","kg_m3":600.}));
    value["properties"].as_array_mut().unwrap().push(json!({"data":isotropic(12e9,0.25),"source_id":"test",
        "conditions":{"temperature_k":293.15,"state":"synthetic"}}));
    let saved = ValidatedCard::from_value(&value).unwrap();
    // Both values were taken at 319a984159, before card schema 2.
    let bytes = concat!(
        r#"{"schema_version":1,"designation":"Original synthetic fixture","family":"wood","sources":[{"id":"test","#,
        r#""title":"Analytic synthetic data, not a material specification","kind":"illustrative","license":"MIT OR Apache-2.0","#,
        r#""reference":null}],"properties":[{"data":{"kind":"density","kg_m3":600.0},"source_id":"test","conditions":"#,
        r#"{"temperature_k":null,"moisture_dry_basis_kg_kg":null,"strain_rate_per_s":null,"state":null}},{"data":{"kind":"elasticity","#,
        r#""model":{"symmetry":"isotropic","young_modulus_pa":12000000000.0,"poisson_ratio":0.25}},"source_id":"test","conditions":"#,
        r#"{"temperature_k":293.15,"moisture_dry_basis_kg_kg":null,"strain_rate_per_s":null,"state":"synthetic"}}]}"#
    );
    assert_eq!(serde_json::to_string(&saved).unwrap(), bytes);
    let material = crate::UserMaterial { name: "Fixture".into(), density: 0.6, appearance: None, physical_card: Some(saved), origin: None };
    assert_eq!(crate::LinkedBodyProperties::fingerprint(&material).unwrap(), "0801faaf6098a2222a35c9f99f30f634eaf059eacc5cdd95d9b4b9fc14f9f6c7");
}

#[test]
fn directional_isotropy_and_principal_axes_match_analytic_values() {
    let iso = admit_card(&card(isotropic(12e9, 0.25))).unwrap();
    let mut equivalent = orthotropic([12e9; 3], [0.25; 3]);
    equivalent["model"]["shear_moduli_pa"] = json!([4.8e9, 4.8e9, 4.8e9]);
    let equivalent = admit_card(&card(equivalent)).unwrap();
    for direction in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [1., 2., 3.], [-1., 2., -3.], [f64::MAX; 3], [1e-320; 3]] {
        let a = iso.directional_modulus(direction).unwrap();
        let b = equivalent.directional_modulus(direction).unwrap();
        assert_eq!(a.young_modulus_pa, 12e9);
        assert!((b.young_modulus_pa / 12e9 - 1.).abs() < 1e-14);
        assert_eq!(a.axes, None);
        assert_eq!(b.axes, Some(MaterialAxes::WoodLrt));
        assert!((a.direction.iter().map(|x| x * x).sum::<f64>() - 1.).abs() < 1e-14);
    }
    let ortho = admit_card(&card(orthotropic([12e9, 3e9, 1e9], [0.2, 0.1, 0.02]))).unwrap();
    for (direction, e) in [([1., 0., 0.], 12e9), ([0., 1., 0.], 3e9), ([0., 0., 1.], 1e9)] {
        assert!((ortho.directional_modulus(direction).unwrap().young_modulus_pa / e - 1.).abs() < 1e-14);
    }
}

#[test]
fn directional_orthotropy_includes_shear_and_reciprocal_coupling() {
    let mut data = orthotropic([12e9, 3e9, 1e9], [0.2, 0.1, 0.02]);
    data["model"]["shear_moduli_pa"] = json!([2e9, 1e9, 0.5e9]);
    let material = admit_card(&card(data)).unwrap();
    // For n=(1,1,0)/sqrt(2), 1/E(n)=(S11+S22+2S12+1/G12)/4.
    let expected = 4. / (1. / 12e9 + 1. / 3e9 - 2. * 0.2 / 12e9 + 1. / 2e9);
    for d in [[1., 1., 0.], [-2., 2., 0.], [1e200, 1e200, 0.]] {
        let r = material.directional_modulus(d).unwrap();
        assert!((r.young_modulus_pa / expected - 1.).abs() < 1e-14);
        assert_eq!(r.validation.source_review_required, vec!["test"]);
        assert!(!r.validation.analysis_solver_available);
    }
    // Independent direct tensor contraction in a general non-principal direction.
    let [x, y, z] = [2. / 3., -1. / 3., 2. / 3.];
    let inverse = x * x * x * x / 12e9
        + y * y * y * y / 3e9
        + z * z * z * z / 1e9
        + x * x * y * y * (1. / 2e9 - 2. * 0.2 / 12e9)
        + y * y * z * z * (1. / 1e9 - 2. * 0.1 / 3e9)
        + z * z * x * x * (1. / 0.5e9 - 2. * 0.02 / 1e9);
    let actual = material.directional_modulus([2., -1., 2.]).unwrap();
    assert!((actual.young_modulus_pa * inverse - 1.).abs() < 1e-14);
}

#[test]
fn directional_queries_refuse_unknown_unstable_and_nonfinite_inputs() {
    let mut material = admit_card(&card(isotropic(12e9, 0.25))).unwrap();
    for d in [[0.; 3], [f64::NAN, 0., 1.], [0., f64::INFINITY, 0.]] {
        assert!(material.directional_modulus(d).is_err());
    }
    material.properties.clear();
    assert!(material.directional_modulus([1., 0., 0.]).is_err());
    material.properties.push(Property {
        data: PropertyData::Elasticity { model: Elasticity::Isotropic { young_modulus_pa: 12e9, poisson_ratio: 0.6 } },
        source_id: "test".into(),
        conditions: Conditions::default(),
        basis: None,
    });
    assert!(material.directional_modulus([1., 0., 0.]).is_err());
}

#[test]
fn isotropic_moduli_match_closed_form_and_auxetic_values_are_valid() {
    let r = validate_card(&card(isotropic(12e9, 0.25))).unwrap();
    assert_eq!(r.isotropic_moduli, Some(IsotropicModuli { shear_pa: 4.8e9, bulk_pa: 8e9 }));
    let r = validate_card(&card(isotropic(12e9, -0.5))).unwrap();
    assert_eq!(r.isotropic_moduli, Some(IsotropicModuli { shear_pa: 12e9, bulk_pa: 2e9 }));
    for nu in [-2., -1., 0.5, 0.6] {
        assert!(validate_card(&card(isotropic(12e9, nu))).is_err());
    }
    for e in [0., -1., 1e16] {
        assert!(validate_card(&card(isotropic(e, 0.25))).is_err());
    }
    assert!(Elasticity::Isotropic { young_modulus_pa: f64::NAN, poisson_ratio: 0.25 }.validate().is_err());
    assert!(Elasticity::Isotropic { young_modulus_pa: 1e-309, poisson_ratio: 0.25 }.validate().is_err());
}

#[test]
fn orthotropy_uses_reciprocity_and_full_positive_definiteness() {
    // With equal E and nu=.25 this is the same normal compliance as isotropy.
    assert!(validate_card(&card(orthotropic([12e9; 3], [0.25; 3]))).is_ok());
    // A general orthotropic ratio may exceed .5: reciprocal nu21 is .08 here.
    assert!(validate_card(&card(orthotropic([10e9, 1e9, 1e9], [0.8, 0., 0.]))).is_ok());
    // Every 2x2 principal minor is positive; the full determinant is negative.
    assert!(validate_card(&card(orthotropic([12e9; 3], [0.6; 3]))).is_err());
    assert!(validate_card(&card(orthotropic([10e9, 1e9, 1e9], [4., 0., 0.]))).is_err());
    assert!(validate_card(&card(orthotropic([0., 1e9, 1e9], [0.; 3]))).is_err());
    let mut bad = card(orthotropic([12e9; 3], [0.25; 3]));
    bad["properties"][0]["data"]["model"]["shear_moduli_pa"] = json!([4e9, 0., 4e9]);
    assert!(validate_card(&bad).is_err());
    // Scaling all moduli changes units of compliance, not its stability verdict.
    assert!(validate_card(&card(orthotropic([12.; 3], [0.25; 3]))).is_ok());
    assert!(validate_card(&card(orthotropic([1e-300, 1e15, 1.], [0.; 3]))).is_ok());
    assert!(validate_card(&card(orthotropic([1e-309, 1., 1.], [0.; 3]))).is_err());
}

#[test]
fn conditions_missing_values_and_source_claims_remain_explicit() {
    let mut value = card(json!({"kind":"density","kg_m3":600.}));
    let r = validate_card(&value).unwrap();
    assert_eq!(r.unspecified_conditions, vec!["density"]);
    assert_eq!(r.source_review_required, vec!["test"]); // Even an explicit license is unverified.
    assert!(!r.analysis_solver_available && !r.rendering_properties_available);
    assert!(r.isotropic_moduli.is_none());
    value["properties"][0]["conditions"] = json!({"temperature_k":293.15,"moisture_dry_basis_kg_kg":1.5,"state":"synthetic wet specimen"});
    assert!(validate_card(&value).unwrap().unspecified_conditions.is_empty());
    value["family"] = json!("polymer");
    value["properties"][0]["conditions"]["moisture_dry_basis_kg_kg"] = json!(150.);
    value["properties"][0]["conditions"]["strain_rate_per_s"] = json!(1.);
    assert!(validate_card(&value).unwrap().unspecified_conditions.is_empty());
    value["properties"] = json!([]);
    let r = validate_card(&value).unwrap();
    assert!(r.property_kinds.is_empty() && r.isotropic_moduli.is_none());
    let parsed: MaterialCard = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::from_value::<MaterialCard>(serde_json::to_value(&parsed).unwrap()).unwrap(), parsed);
}

#[test]
fn missing_condition_fields_follow_family_policy_without_inventing_values() {
    for (family, extra) in
        [("wood", Some("moisture_dry_basis_kg_kg")), ("polymer", Some("strain_rate_per_s")), ("glass", None), ("metal", None), ("other", None)]
    {
        let mut value = card(json!({"kind":"density","kg_m3":600.}));
        value["family"] = json!(family);
        let mut expected = vec!["temperature_k", "state"];
        expected.extend(extra);
        let result = validate_card(&value).unwrap();
        assert_eq!(result.missing_condition_fields, BTreeMap::from([("density".into(), expected.iter().map(|s| (*s).into()).collect())]));
        assert_eq!(result.unspecified_conditions, vec!["density"]);

        // Explicit zero dry-basis moisture is known; no wet/dry conversion or default is inferred.
        value["properties"][0]["conditions"] =
            json!({"temperature_k":293.15,"state":"synthetic","moisture_dry_basis_kg_kg":0.,"strain_rate_per_s":1.});
        assert!(validate_card(&value).unwrap().missing_condition_fields.is_empty());
        for field in expected {
            let mut partial = value.clone();
            partial["properties"][0]["conditions"].as_object_mut().unwrap().remove(field);
            let result = validate_card(&partial).unwrap();
            assert_eq!(result.missing_condition_fields, BTreeMap::from([("density".into(), vec![field.into()])]));
            assert_eq!(result.unspecified_conditions, vec!["density"]);
        }
        value["properties"] = json!([]);
        let result = validate_card(&value).unwrap();
        assert!(result.missing_condition_fields.is_empty() && result.unspecified_conditions.is_empty());
    }
}

#[test]
fn missing_condition_fields_are_per_property_and_reports_remain_backward_readable() {
    let mut value = card(json!({"kind":"density","kg_m3":600.}));
    value["properties"][0]["conditions"] = json!({"temperature_k":293.15,"state":"synthetic"});
    value["properties"].as_array_mut().unwrap().push(json!({"data":isotropic(12e9,0.25),"source_id":"test",
        "conditions":{"state":"synthetic","moisture_dry_basis_kg_kg":1.5}}));
    let before = value.clone();
    let result = validate_card(&value).unwrap();
    let expected = json!({"density":["moisture_dry_basis_kg_kg"],"elasticity":["temperature_k"]});
    let serialized = serde_json::to_value(&result).unwrap();
    assert_eq!(serialized["missing_condition_fields"], expected);
    assert_eq!(result.unspecified_conditions, vec!["density", "elasticity"]);
    assert_eq!(value, before);
    assert_eq!(serde_json::from_value::<Validation>(serialized.clone()).unwrap(), result);
    let mut old = serialized;
    old.as_object_mut().unwrap().remove("missing_condition_fields");
    let old: Validation = serde_json::from_value(old).unwrap();
    assert!(old.missing_condition_fields.is_empty());
    assert_eq!(old.unspecified_conditions, result.unspecified_conditions);
    assert_eq!(old.source_review_required, result.source_review_required);
}

#[test]
fn thermal_properties_accept_negative_expansion_but_not_negative_conductivity() {
    assert!(validate_card(&card(json!({"kind":"thermal_expansion","per_k":[-1e-6,0.,2e-6],"axes":"material123"}))).is_ok());
    assert!(validate_card(&card(json!({"kind":"thermal_conductivity","w_m_k":[1.,0.,1.],"axes":"material123"}))).is_err());
    assert!(validate_card(&card(json!({"kind":"specific_heat","j_kg_k":500.}))).is_ok());
    for kind in ["tensile_strength", "compressive_strength", "yield_strength", "shear_strength"] {
        assert!(validate_card(&card(json!({"kind":kind,"pa":1e8}))).is_ok());
        assert!(validate_card(&card(json!({"kind":kind,"pa":-1.}))).is_err());
    }
}

#[test]
fn hostile_units_sources_fields_and_budgets_are_rejected() {
    let valid = card(isotropic(12e9, 0.25));
    let mut bad = valid.clone();
    bad["properties"][0]["data"]["model"]["young_modulus_mpa"] = json!(12.);
    assert!(validate_card(&bad).is_err());
    let mut bad = valid.clone();
    bad["properties"][0]["source_id"] = json!("unknown");
    assert!(validate_card(&bad).is_err());
    let mut bad = valid.clone();
    bad["properties"] = json!([valid["properties"][0], valid["properties"][0]]);
    assert!(validate_card(&bad).is_err());
    let mut bad = valid.clone();
    bad["sources"] = json!([valid["sources"][0], valid["sources"][0]]);
    assert!(validate_card(&bad).is_err());
    let mut bad = valid.clone();
    bad["schema_version"] = json!(3);
    assert!(validate_card(&bad).is_err());
    let mut bad = valid.clone();
    bad["designation"] = json!("x".repeat(257));
    assert!(validate_card(&bad).is_err());
    let mut bad = valid.clone();
    bad["properties"][0]["conditions"] = json!({"moisture_dry_basis_kg_kg":-1.});
    assert!(validate_card(&bad).is_err());
    assert!(validate_card(&json!(vec![Value::Null; 33])).is_err());
    assert!(validate_card(&json!("x".repeat(256 * 1024 + 1))).is_err());
    let mut deep = Value::Null;
    for _ in 0..14 {
        deep = json!([deep]);
    }
    assert!(validate_card(&deep).is_err());
}

/// A property citing the fixture's source, with an optional direction and basis.
fn property(data: Value, direction: Option<&str>, basis: Option<&str>) -> Value {
    let mut p = json!({"data":data,"source_id":"test"});
    if let Some(direction) = direction {
        p["conditions"] = json!({"direction":direction});
    }
    if let Some(basis) = basis {
        p["basis"] = json!(basis);
    }
    p
}
fn card_of(version: u32, properties: Vec<Value>) -> Value {
    let mut value = card(json!({"kind":"density","kg_m3":600.}));
    value["schema_version"] = json!(version);
    value["properties"] = json!(properties);
    value
}
fn refusal(value: &Value) -> String {
    validate_card(value).unwrap_err().to_string()
}
fn tensile() -> Value {
    json!({"kind":"tensile_strength","pa":5e7})
}

#[test]
fn the_version_is_the_lowest_that_holds_the_card() {
    let plain = card_of(1, vec![property(tensile(), None, None)]);
    let mut method = property(tensile(), None, None);
    method["conditions"] = json!({"method":"ISO 527-2, 1A"});
    let uses: Vec<(Value, &str)> = vec![
        (card_of(1, vec![property(tensile(), None, Some("typical"))]), "a basis"),
        (card_of(1, vec![property(tensile(), Some("z"), None)]), "a direction"),
        (card_of(1, vec![method]), "a test method"),
        (card_of(1, vec![property(json!({"kind":"elongation_break","ratio":0.58}), None, None)]), "elongation_break"),
        (card_of(1, vec![property(json!({"kind":"tensile_modulus","pa":3e9}), None, None)]), "tensile_modulus"),
        (with(&plain, "description", json!("A plain\nparagraph.")), "a description"),
        (with(&plain, "designations", json!(["1.4401", "AISI 316"])), "other designations"),
        (with(&plain, "similar_to", json!(["SUS316"])), "similar designations"),
    ];
    for (v1, what) in uses {
        // Each schema 2 field alone needs schema 2, and schema 2 holds it.
        let message = refusal(&v1);
        assert!(message.contains(what) && message.contains("schema_version 2"), "{message}");
        let v2 = with(&v1, "schema_version", json!(2));
        assert_eq!(validate_card(&v2).unwrap().schema_version, 2, "{what}");
        let parsed = admit_card(&v2).unwrap();
        assert_eq!(parsed.needed_version(), 2);
        assert_eq!(admit_card(&serde_json::to_value(&parsed).unwrap()).unwrap(), parsed, "{what} round-trips");
    }
    assert_eq!(validate_card(&plain).unwrap().schema_version, 1);
    assert_eq!(admit_card(&plain).unwrap().needed_version(), 1);
    assert!(refusal(&with(&plain, "schema_version", json!(2))).contains("fits schema_version 1"));
    assert!(refusal(&with(&plain, "schema_version", json!(0))).contains("expected 1, 2, 3 or 4"));
}

/// Schema 3 holds the design values of wrought metal: grain directions across the rolling
/// direction, compressive yield, bearing strength at an edge distance, compression modulus, and
/// the product form and thickness range a value holds for (#27576).
#[test]
fn schema_3_holds_aerospace_design_values() {
    let fcy = json!({"kind":"compressive_yield_strength","pa":2.4e8});
    let bearing = |kind: &str, e_d: f64| json!({"kind":kind,"pa":4.6e8,"edge_distance_ratio":e_d});
    let mut form = property(tensile(), None, None);
    form["conditions"] = json!({"product_form":"sheet"});
    let mut thin = property(tensile(), None, None);
    thin["conditions"] = json!({"thickness_max_m":0.0063});
    let uses: Vec<(Value, &str)> = vec![
        (property(fcy.clone(), None, None), "compressive_yield_strength"),
        (property(bearing("bearing_ultimate_strength", 1.5), None, None), "bearing_ultimate_strength"),
        (property(bearing("bearing_yield_strength", 2.), None, None), "bearing_yield_strength"),
        (property(json!({"kind":"compression_modulus","pa":7e10}), None, None), "compression_modulus"),
        (property(json!({"kind":"shear_modulus","pa":2.7e10}), None, None), "shear_modulus"),
        (property(tensile(), Some("long_transverse"), None), "a grain direction"),
        (property(tensile(), Some("short_transverse"), None), "a grain direction"),
        (form, "a product form"),
        (thin, "a thickness range"),
    ];
    for (p, what) in uses {
        // Schemas 1 and 2 refuse each, naming it and schema 3; schema 3 holds it and round-trips.
        for older in [1, 2] {
            let message = refusal(&card_of(older, vec![p.clone()]));
            assert!(message.contains(what) && message.contains("schema_version 3"), "{older}: {message}");
        }
        let v3 = card_of(3, vec![p]);
        assert_eq!(validate_card(&v3).unwrap().schema_version, 3, "{what}");
        let parsed = admit_card(&v3).unwrap();
        assert_eq!(parsed.needed_version(), 3, "{what}");
        assert_eq!(admit_card(&serde_json::to_value(&parsed).unwrap()).unwrap(), parsed, "{what} round-trips");
    }
    // Schema 3 holds only what schema 2 can't: a schema 2 card stays schema 2.
    let v2 = card_of(3, vec![property(tensile(), Some("longitudinal"), Some("a_basis"))]);
    assert!(refusal(&v2).contains("fits schema_version 2"), "{}", refusal(&v2));
    assert!(refusal(&card_of(5, vec![property(fcy.clone(), None, None)])).contains("expected 1, 2, 3 or 4"));

    // A bearing value repeats by its edge distance; each strength repeats by grain direction and basis.
    let ok = |properties: Vec<Value>| validate_card(&card_of(3, properties)).map(|_| ()).map_err(|e| e.to_string());
    let labels =
        |properties: Vec<Value>| -> Vec<String> { admit_card(&card_of(3, properties)).unwrap().properties.iter().map(Property::label).collect() };
    let bru = vec![
        property(bearing("bearing_ultimate_strength", 1.5), None, Some("a_basis")),
        property(bearing("bearing_ultimate_strength", 2.), None, Some("a_basis")),
        property(bearing("bearing_ultimate_strength", 2.), None, Some("b_basis")),
    ];
    assert_eq!(ok(bru.clone()), Ok(()));
    assert_eq!(
        labels(bru),
        ["bearing_ultimate_strength:e_d_1.5:a_basis", "bearing_ultimate_strength:e_d_2:a_basis", "bearing_ultimate_strength:e_d_2:b_basis"]
    );
    let twice = ok(vec![property(bearing("bearing_yield_strength", 1.5), None, None), property(bearing("bearing_yield_strength", 1.5), None, None)]);
    assert!(twice.unwrap_err().contains("edge distance"));
    let grain = vec![
        property(fcy.clone(), Some("longitudinal"), Some("b_basis")),
        property(fcy.clone(), Some("long_transverse"), Some("b_basis")),
        property(fcy, Some("short_transverse"), Some("b_basis")),
    ];
    assert_eq!(
        labels(grain.clone()),
        [
            "compressive_yield_strength:longitudinal:b_basis",
            "compressive_yield_strength:long_transverse:b_basis",
            "compressive_yield_strength:short_transverse:b_basis"
        ]
    );
    assert_eq!(ok(grain), Ok(()));

    // Bounds: a positive edge distance ratio up to 100, and thicknesses from above 0 to 10 m, the least first.
    for (e_d, valid) in [(0., false), (1.5, true), (100., true), (101., false)] {
        assert_eq!(ok(vec![property(bearing("bearing_yield_strength", e_d), None, None)]).is_ok(), valid, "e/D {e_d}");
    }
    let range = |min: Value, max: Value| {
        let mut p = property(tensile(), None, None);
        p["conditions"] = json!({"product_form":"plate","thickness_min_m":min,"thickness_max_m":max});
        ok(vec![p])
    };
    assert_eq!(range(json!(0.00025), json!(0.0063)), Ok(()));
    assert_eq!(range(json!(0.0063), json!(0.0063)), Ok(()));
    assert!(range(json!(0.0063), json!(0.00025)).unwrap_err().contains("thickness_min_m is above thickness_max_m"));
    for (min, max) in [(json!(0.), json!(0.001)), (json!(-0.001), json!(0.001)), (json!(0.001), json!(10.5)), (json!(null), json!(0.))] {
        assert!(range(min.clone(), max.clone()).is_err(), "{min} to {max}");
    }
    let mut unknown = property(tensile(), None, None);
    unknown["conditions"] = json!({"product_form":"foam"});
    assert!(ok(vec![unknown]).unwrap_err().contains("unknown variant"), "a later build's form reads as newer");
}

/// Schema 4 adds the conditions and values a metals handbook prints and schema 3 can't hold: each alone
/// is refused before it, naming it, and round-trips in it.
#[test]
fn schema_4_holds_size_temperature_casting_and_transverse_conditions() {
    let under = |conditions: Value| {
        let mut p = property(tensile(), None, None);
        p["conditions"] = conditions;
        p
    };
    let kind = |data: Value| property(data, None, None);
    let uses: Vec<(Value, &str)> = vec![
        (kind(json!({"kind":"reduction_of_area","ratio":0.25})), "reduction_of_area"),
        (kind(json!({"kind":"poisson_ratio","ratio":0.34})), "poisson_ratio"),
        (kind(json!({"kind":"secondary_modulus","pa":6.55e10})), "secondary_modulus"),
        (kind(json!({"kind":"secondary_compression_modulus","pa":6.7e10})), "secondary_compression_modulus"),
        (property(tensile(), Some("transverse"), None), "transverse or diagonal"),
        (property(tensile(), Some("diagonal"), None), "transverse or diagonal"),
        (under(json!({"temperature_k":293.15,"temperature_max_k":373.15})), "a temperature range"),
        (under(json!({"diameter_max_m":0.0762})), "a diameter range"),
        (under(json!({"area_min_m2":0.0161,"area_max_m2":0.0206})), "a cross-section area range"),
        (under(json!({"product_form":"casting","casting_class":"10"})), "a casting class"),
        (under(json!({"product_form":"casting","casting_location":"other_area"})), "a casting location"),
    ];
    for (p, what) in uses {
        for older in [1, 2, 3] {
            let message = refusal(&card_of(older, vec![p.clone()]));
            assert!(message.contains(what) && message.contains("schema_version 4"), "{older}: {message}");
        }
        let v4 = card_of(4, vec![p]);
        assert_eq!(validate_card(&v4).unwrap().schema_version, 4, "{what}");
        let parsed = admit_card(&v4).unwrap();
        assert_eq!(admit_card(&serde_json::to_value(&parsed).unwrap()).unwrap(), parsed, "{what} round-trips");
    }
    // A card that fits an older schema stays there.
    let v3 = card_of(4, vec![under(json!({"thickness_max_m":0.0063}))]);
    assert!(refusal(&v3).contains("fits schema_version 3"), "{}", refusal(&v3));

    // Bounds, and conditions that contradict each other.
    let ok = |conditions: Value| validate_card(&card_of(4, vec![under(conditions)])).map(|_| ()).map_err(|e| e.to_string());
    assert_eq!(ok(json!({"diameter_min_m":0.05,"diameter_max_m":0.05})), Ok(()));
    assert_eq!(ok(json!({"casting_class":"2","casting_location":"designated_area"})), Ok(()), "the product form may be left out");
    for (conditions, why) in [
        (json!({"diameter_min_m":0.2,"diameter_max_m":0.1}), "diameter_min_m is above diameter_max_m"),
        (json!({"area_min_m2":0.2,"area_max_m2":0.1}), "area_min_m2 is above area_max_m2"),
        (json!({"diameter_max_m":0.}), "diameter_max_m"),
        (json!({"diameter_max_m":10.5}), "diameter_max_m"),
        (json!({"area_max_m2":101.}), "area_max_m2"),
        (json!({"temperature_max_k":373.15}), "needs a temperature_k"),
        (json!({"temperature_k":400.,"temperature_max_k":373.15}), "needs a temperature_k"),
        (json!({"product_form":"plate","casting_class":"2"}), "product form casting"),
        (json!({"product_form":"forging","casting_location":"any_area"}), "product form casting"),
        (json!({"casting_class":" "}), "casting_class"),
    ] {
        assert!(ok(conditions.clone()).unwrap_err().contains(why), "{conditions}");
    }
    for (ratio, valid) in [(0., false), (0.001, true), (1., true), (1.01, false)] {
        let card = card_of(4, vec![kind(json!({"kind":"reduction_of_area","ratio":ratio}))]);
        assert_eq!(validate_card(&card).is_ok(), valid, "a reduction of area of {ratio}");
    }
}

/// From schema 4 a value repeats for another thickness or test method, and each repeat keeps a label
/// of its own, which the reports use as a key.
#[test]
fn a_value_repeats_for_a_thickness_apart_or_another_test_method() {
    let elongation = |ratio: f64, conditions: Value| {
        let mut p = property(json!({"kind":"elongation_break","ratio":ratio}), None, Some("minimum"));
        p["conditions"] = conditions;
        p
    };
    let thin = elongation(0.08, json!({"direction":"long_transverse","thickness_min_m":0.0002,"thickness_max_m":0.0005}));
    let thick = elongation(0.1, json!({"direction":"long_transverse","thickness_min_m":0.0005}));
    let card = card_of(4, vec![thin.clone(), thick.clone()]);
    let report = validate_card(&card).unwrap();
    let labels = ["elongation_break:long_transverse:minimum:t_0.0002-0.0005", "elongation_break:long_transverse:minimum:t_0.0005-"];
    assert_eq!(admit_card(&card).unwrap().labels(), labels);
    assert_eq!(report.missing_condition_fields.keys().map(String::as_str).collect::<Vec<_>>(), labels);
    let message = refusal(&card_of(3, vec![thin.clone(), thick.clone()]));
    assert!(message.contains("repeats by its thickness or test method") && message.contains("schema_version 4"), "{message}");
    // A value that doesn't repeat keeps the label it had.
    assert_eq!(admit_card(&card_of(3, vec![thin.clone()])).unwrap().labels(), ["elongation_break:long_transverse:minimum"]);

    // Ranges that overlap, and a value for every thickness beside one for some, could both hold.
    for other in [json!({"direction":"long_transverse","thickness_min_m":0.0004}), json!({"direction":"long_transverse"})] {
        let pair = vec![thin.clone(), elongation(0.1, other.clone())];
        // The same beside a value that needs schema 4.
        let beside = [pair.clone(), vec![property(json!({"kind":"poisson_ratio","ratio":0.34}), None, None)]].concat();
        for card in [card_of(3, pair), card_of(4, beside)] {
            let message = refusal(&card);
            assert!(message.contains("two elongation_break:long_transverse:minimum values"), "{message}");
        }
    }
    // Two test methods, but not the same one twice, nor one that isn't named.
    let gauge = |method: &str| elongation(0.06, json!({"method":method}));
    let card = card_of(4, vec![gauge("Gauge length 2 in."), gauge("Gauge length 1 in.")]);
    assert!(validate_card(&card).is_ok());
    assert_eq!(admit_card(&card).unwrap().labels()[1], "elongation_break:minimum:method_Gauge length 1 in.");
    assert!(validate_card(&card_of(4, vec![gauge("ISO 6892-1"), gauge("ISO 6892-1")])).is_err());
    assert!(validate_card(&card_of(4, vec![gauge("ISO 6892-1"), elongation(0.06, json!({}))])).is_err());
    // One exact thickness twice is no repeat apart, unless the test methods differ.
    let exact = |ratio: f64, method: Option<&str>| {
        let mut conditions = json!({"thickness_min_m":0.001,"thickness_max_m":0.001});
        if let Some(method) = method {
            conditions["method"] = json!(method);
        }
        elongation(ratio, conditions)
    };
    for version in [3, 4] {
        let extra = (version == 4).then(|| property(json!({"kind":"poisson_ratio","ratio":0.34}), None, None));
        let card = card_of(version, [exact(0.08, None), exact(0.12, None)].into_iter().chain(extra).collect());
        assert!(refusal(&card).contains("two elongation_break:minimum values"), "{version}: {}", refusal(&card));
    }
    let methods = card_of(4, vec![exact(0.08, Some("Gauge length 2 in.")), exact(0.12, Some("Gauge length 1 in."))]);
    assert_eq!(validate_card(&methods).unwrap().missing_condition_fields.len(), 2, "each has a label of its own");
    // Two exact thicknesses, and an exact one at the end of a range, are apart.
    let at = |min: f64, max: f64| elongation(0.1, json!({"thickness_min_m":min,"thickness_max_m":max}));
    assert!(validate_card(&card_of(4, vec![at(0.001, 0.001), at(0.002, 0.002), at(0.002, 0.003)])).is_ok());
    // A method whose text reads like a thickness still gets another label.
    let mut thick = gauge("ISO 6892-1");
    thick["conditions"]["thickness_min_m"] = json!(0.001);
    thick["conditions"]["thickness_max_m"] = json!(0.002);
    let alike = card_of(4, vec![thick, gauge("t_0.001-0.002:method_ISO 6892-1")]);
    assert_eq!(validate_card(&alike).unwrap().missing_condition_fields.len(), 2);

    // A kind a card holds once stays single, whatever its conditions.
    let mut density = property(json!({"kind":"density","kg_m3":2700.0}), None, None);
    density["conditions"] = json!({"thickness_max_m":0.001});
    let mut other = density.clone();
    other["conditions"] = json!({"thickness_min_m":0.001});
    assert!(refusal(&card_of(3, vec![density, other])).contains("a card holds one"));
}

/// Thick plate prints up to 37 values. A schema 2 reader refuses a card past 32, so one with more
/// is schema 3 even when it holds nothing else that is new.
#[test]
fn a_card_with_more_than_32_properties_is_schema_3() {
    // Schema 2 values only: one strength by direction and basis, each label once.
    let directions = ["axis1", "axis2", "axis3", "longitudinal", "radial", "tangential", "xy", "xz", "z"];
    let bases = ["minimum", "typical", "nominal", "characteristic", "a_basis", "b_basis", "maximum"];
    let values = |n: usize| -> Vec<Value> {
        directions
            .iter()
            .flat_map(|d| bases.iter().map(|b| property(tensile(), Some(d), Some(b))))
            .chain([property(tensile(), None, None)])
            .chain([property(tensile(), None, Some("typical"))])
            .take(n)
            .collect()
    };
    assert_eq!(values(65).len(), 65);
    assert_eq!(validate_card(&card_of(2, values(32))).unwrap().schema_version, 2);
    assert!(refusal(&card_of(3, values(32))).contains("fits schema_version 2"));
    for n in [33, 64] {
        let message = refusal(&card_of(2, values(n)));
        assert!(message.contains("more than 32 properties") && message.contains("schema_version 3"), "{n}: {message}");
        assert_eq!(validate_card(&card_of(3, values(n))).unwrap().schema_version, 3, "{n}");
    }
    assert!(validate_card(&card_of(3, values(65))).is_err(), "64 is the most");
}

fn with(value: &Value, field: &str, x: Value) -> Value {
    let mut value = value.clone();
    value[field] = x;
    value
}

#[test]
fn a_kind_repeats_only_when_the_repeats_differ() {
    let labels =
        |properties: Vec<Value>| -> Vec<String> { admit_card(&card_of(2, properties)).unwrap().properties.iter().map(Property::label).collect() };
    let ok = |properties: Vec<Value>| validate_card(&card_of(2, properties)).map(|_| ()).map_err(|e| e.to_string());
    let by_layer = vec![property(tensile(), Some("xy"), Some("typical")), property(tensile(), Some("z"), Some("typical"))];
    assert_eq!(ok(by_layer.clone()), Ok(()));
    assert_eq!(labels(by_layer), ["tensile_strength:xy:typical", "tensile_strength:z:typical"]);
    let twice = ok(vec![property(tensile(), Some("z"), None), property(tensile(), Some("z"), None)]).unwrap_err();
    assert!(twice.contains("two tensile_strength:z values"), "{twice}");
    let yield_ = json!({"kind":"yield_strength","pa":2.75e8});
    assert_eq!(ok(vec![property(yield_.clone(), None, Some("minimum")), property(yield_, None, Some("typical"))]), Ok(()));
    let mut warm = property(tensile(), Some("z"), None);
    warm["conditions"]["temperature_k"] = json!(373.15);
    let tables = ok(vec![property(tensile(), Some("z"), None), warm]).unwrap_err();
    assert!(tables.contains("temperature tables come later"), "{tables}");
    let density = json!({"kind":"density","kg_m3":1240.});
    assert!(ok(vec![property(density.clone(), Some("z"), None)]).unwrap_err().contains("takes no direction"));
    assert!(ok(vec![property(density.clone(), None, Some("minimum")), property(density, None, Some("typical"))]).unwrap_err().contains("holds one"));
    let hdt = |load: Option<f64>| property(json!({"kind":"heat_deflection","k":328.15,"load_pa":load}), None, Some("typical"));
    assert_eq!(ok(vec![hdt(Some(0.45e6)), hdt(Some(1.8e6))]), Ok(()));
    assert_eq!(labels(vec![hdt(Some(1.8e6))]), ["heat_deflection:1800000_pa:typical"]);
    assert!(ok(vec![hdt(None), hdt(None)]).unwrap_err().contains("two heat_deflection:typical values"));
    assert!(ok(vec![property(json!({"kind":"heat_deflection","k":328.15}), Some("z"), None)]).unwrap_err().contains("takes no direction"));
    let shore = |scale: &str| property(json!({"kind":"hardness","scale":scale,"value":60.}), None, None);
    assert_eq!(ok(vec![shore("shore_a"), shore("shore_d")]), Ok(()));
    assert_eq!(labels(vec![shore("shore_a")]), ["hardness:shore_a"]);
}

#[test]
fn new_kinds_keep_their_bounds() {
    let one = |data: Value| validate_card(&card_of(2, vec![property(data, None, None)])).is_ok();
    for (ratio, valid) in [(0., false), (0.58, true), (100., true), (101., false)] {
        assert_eq!(one(json!({"kind":"elongation_break","ratio":ratio})), valid, "elongation {ratio}");
    }
    for (scale, value, valid) in [
        ("shore_a", 0., true),
        ("shore_a", 101., false),
        ("shore_d", 100., true),
        ("rockwell_c", 101., false),
        ("rockwell_b", 130., true),
        ("rockwell_b", 131., false),
        ("brinell", 0., false),
        ("vickers", 1e5, true),
        ("vickers", 1.1e5, false),
    ] {
        assert_eq!(one(json!({"kind":"hardness","scale":scale,"value":value})), valid, "{scale} {value}");
    }
    let janka = refusal(&card_of(2, vec![property(json!({"kind":"hardness","scale":"janka","value":4000.}), None, None)]));
    assert!(janka.contains("unknown variant"), "a later build's scale reads as newer: {janka}");
    assert!(!one(json!({"kind":"heat_deflection","k":0.})));
    assert!(!one(json!({"kind":"heat_deflection","k":328.15,"load_pa":0.})));
    assert!(one(json!({"kind":"heat_deflection","k":328.15,"load_pa":8e6})));
    for kind in ["proof_stress", "flexural_strength", "flexural_modulus", "tensile_modulus"] {
        assert!(one(json!({"kind":kind,"pa":5.8e8})), "{kind}");
        assert!(!one(json!({"kind":kind,"pa":-1.})), "{kind}");
        assert!(!one(json!({"kind":kind,"pa":1e16})), "{kind}");
    }
    // JSON has no NaN; a card made in code is still checked.
    let mut typed = admit_card(&card_of(2, vec![property(json!({"kind":"proof_stress","pa":5.8e8}), None, None)])).unwrap();
    typed.properties[0].data = PropertyData::ProofStress { pa: f64::NAN };
    assert!(typed.validate().is_err());

    let base = card_of(2, vec![property(tensile(), None, Some("typical"))]);
    assert!(validate_card(&with(&base, "description", json!("Line one.\r\n\tLine two."))).is_ok());
    for description in [json!("A\u{0}B"), json!("\u{1b}[31m"), json!(" \n "), json!("x".repeat(4097))] {
        assert!(validate_card(&with(&base, "description", description.clone())).is_err(), "{description}");
    }
    assert!(validate_card(&with(&base, "designations", json!(["x".repeat(128)]))).is_ok());
    assert!(validate_card(&with(&base, "designations", json!(["x".repeat(129)]))).is_err());
    assert!(validate_card(&with(&base, "similar_to", json!(vec!["SUS316"; 33]))).is_err());
    assert!(validate_card(&with(&base, "similar_to", json!(["new\nline"]))).is_err());
    let mut method = base.clone();
    method["properties"][0]["conditions"] = json!({"method":"m".repeat(257)});
    assert!(validate_card(&method).is_err());
    method["properties"][0]["conditions"] = json!({"method":"m".repeat(256)});
    assert!(validate_card(&method).is_ok());
}

#[test]
fn report_labels_name_each_repeat() {
    let value = card_of(
        2,
        vec![
            property(tensile(), Some("xy"), Some("typical")),
            property(tensile(), Some("z"), None),
            property(json!({"kind":"heat_deflection","k":328.15}), None, Some("typical")),
        ],
    );
    let report = validate_card(&value).unwrap();
    let wood = vec!["temperature_k".to_string(), "state".into(), "moisture_dry_basis_kg_kg".into()];
    let mut hdt = wood.clone();
    hdt.push("load_pa".into());
    assert_eq!(
        report.missing_condition_fields,
        BTreeMap::from([
            ("heat_deflection:typical".into(), hdt),
            ("tensile_strength:xy:typical".into(), wood.clone()),
            ("tensile_strength:z".into(), wood)
        ])
    );
    assert_eq!(report.unspecified_conditions, ["tensile_strength:xy:typical", "tensile_strength:z", "heat_deflection:typical"]);
    assert_eq!(report.unspecified_basis, ["tensile_strength:z"]);
    assert_eq!(report.property_kinds, ["heat_deflection", "tensile_strength"]);
    // A schema 1 card's labels are its kinds, so its report keeps today's keys.
    let old = validate_card(&card(json!({"kind":"density","kg_m3":600.}))).unwrap();
    assert_eq!(old.missing_condition_fields.keys().collect::<Vec<_>>(), ["density"]);
    assert_eq!(old.unspecified_basis, ["density"]);
    // An older report without the basis list still reads.
    let mut saved = serde_json::to_value(&old).unwrap();
    saved.as_object_mut().unwrap().remove("unspecified_basis");
    assert!(serde_json::from_value::<Validation>(saved).unwrap().unspecified_basis.is_empty());
}
