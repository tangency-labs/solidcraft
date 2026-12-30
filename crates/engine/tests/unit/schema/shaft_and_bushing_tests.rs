use solidcraft_derive::json;

use super::{
    ExpansionQuantity, ForceQuantity, MomentQuantity, ShaftAndBushingCheck, ShaftAndBushingParams, SlidingQuantity, StressQuantity, TiltQuantity,
    TurningQuantity, ViscosityQuantity, WarmingQuantity,
};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

const CMD: &str = "inspect.shaft_and_bushing";

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ShaftAndBushingParams>(), &["bearings", "bushing", "previous", "shaft"]);
}

#[test]
fn full_and_empty_replies_match_the_schema() {
    let schema = output_schema_for::<ShaftAndBushingCheck>();
    let schema = schema.as_value();
    let mut s = session_at(ParamCheck::Strict);
    s.execute("solid.cylinder", &json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 25, "body_name": "Pin"})).unwrap();
    let faces = s.execute("model.faces", &json!({"body": "Pin"})).unwrap()["faces"].clone();
    let round = faces.as_array().unwrap().iter().find(|f| f["surface_type"] == "cylinder").unwrap()["index"].clone();
    let pick = json!({"body": "Pin", "face": round});
    let full = json!({
        "shaft": {"diameter": pick, "bore": "5 mm", "supports": [0, 200], "load": {"at": 60, "force": "1 kN"}, "torque": "20 N·m",
            "allowable_stress": "120 N/mm²", "hypothesis": "maximum_shear"},
        "bushing": {"force": 700, "diameter": pick, "length": pick, "speed": "25 rev/s", "revolutions": 1e6, "allowable_pressure": 10, "allowable_speed": 2},
        "previous": "none"
    });
    let more = json!({
        "shaft": {"sections": [{"length": 100, "diameter": pick}, {"length": 110, "diameter": 30, "bore": 5}], "sections_from": -5, "supports": [0, 200],
            "load": [{"at": 60, "force": "1 kN"}, {"at": 205, "axial": -300, "moment": "5 N·m"}], "axial_support": "second", "torque": 0,
            "elastic_modulus": "210 GPa", "allowable_deflection": "1 mm", "allowable_tilt": "2 mrad"},
        "bushing": {"force": 20, "diameter": 20, "length": 10, "speed": 3000,
            "clearance": {"bore": 20.1, "shaft": pick, "bushing_expansion": "18 ppm/K", "shaft_expansion": 12e-6, "bushing_rise": 10, "shaft_rise": "10 °C",
                "required": 0.01},
            "film": {"viscosity": "50 mPa·s", "required": "5 µm"}},
        "bearings": [
            {"support": "first", "kind": "ball", "rating": "14 kN", "speed": 1500, "reliability_factor": 1, "condition_factor": 1.1, "required_hours": 1000},
            {"support": "second", "kind": "roller", "x": 0.5, "y": 2, "rating": "14 kN"},
            {"equivalent_load": 500}
        ]
    });
    for p in [full, more, json!({"shaft": {}}), json!({"bushing": {}}), json!({"bearings": [{}]})] {
        let r = s.execute(CMD, &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    }
    for bad in [
        json!({"shaft": {}, "shafts": {}}),
        json!({"shaft": {"diametre": 5}}),
        json!({"bushing": {"load": 5}}),
        json!({"shaft": {"load": [{"at": 0, "froce": 5}]}}),
    ] {
        assert!(s.execute(CMD, &bad).is_err(), "{bad}");
    }
}

/// Each unit against its definition: a pound of force is 0.45359237 kg · 9.80665 m/s², an inch
/// 25.4 mm.
#[test]
fn typed_quantities_are_read_in_their_units() {
    let pound = 0.453_592_37 * 9.806_65;
    let close = |got: f64, want: f64, text: &str| assert!((got - want).abs() <= 1e-12 * want.abs(), "{text}: {got} is not {want}");
    macro_rules! reads {
        ($of:ident, $($text:literal => $want:expr),+) => {$(
            let value: $of = serde_json::from_value(json!($text)).unwrap_or_else(|e| panic!("{}: {e}", $text));
            close(value.0.value, $want, $text);
            assert_eq!(value.0.given.as_deref(), Some($text.trim()));
        )+};
    }
    reads!(ForceQuantity, "5" => 5.0, "5 N" => 5.0, "-.5kN" => -500.0, " 1.5e3 N " => 1500.0, "2 lbf" => 2.0 * pound);
    reads!(MomentQuantity, "5 N m" => 5.0, "5 Nm" => 5.0, "5 N·m" => 5.0, "5000 N mm" => 5.0, "5000 N·mm" => 5.0, "5000 Nmm" => 5.0, "5 kN m" => 5000.0,
        "5 kNm" => 5000.0, "1 lbf in" => pound * 0.0254, "1 lbf ft" => pound * 0.3048);
    reads!(StressQuantity, "5 MPa" => 5.0, "5 N/mm²" => 5.0, "5 N/mm2" => 5.0, "5 kPa" => 0.005, "5 GPa" => 5000.0, "5 Pa" => 5e-6, "1 psi" => pound / 645.16,
        "1 ksi" => pound * 1000.0 / 645.16);
    reads!(TurningQuantity, "1500 rpm" => 1500.0, "1500 rev/min" => 1500.0, "25 rev/s" => 1500.0, "1 rad/s" => 30.0 / std::f64::consts::PI);
    reads!(SlidingQuantity, "2 m/s" => 2.0, "2000 mm/s" => 2.0, "120 m/min" => 2.0, "1000 ft/min" => 5.08);
    reads!(TiltQuantity, "2" => 2.0, "2 mrad" => 2.0, "0.002 rad" => 2.0, "0.18 deg" => std::f64::consts::PI, "0.18°" => std::f64::consts::PI);
    reads!(ExpansionQuantity, "12e-6" => 12e-6, "12e-6 1/K" => 12e-6, "12 ppm/K" => 12e-6, "12 µm/m/K" => 12e-6, "10 ppm/°F" => 18e-6);
    reads!(WarmingQuantity, "-40" => -40.0, "40 K" => 40.0, "40 °C" => 40.0, "90 °F" => 50.0);
    reads!(ViscosityQuantity, "50" => 50.0, "50 mPa·s" => 50.0, "50 cP" => 50.0, "0.05 Pa·s" => 50.0);
    let plain: ForceQuantity = serde_json::from_value(json!(-12)).unwrap();
    assert_eq!((plain.0.value, plain.0.given), (-12.0, None));
    for wrong in
        [json!("5 mN"), json!("5 n"), json!("5 N m"), json!("k N"), json!(""), json!("inf N"), json!("NaN"), json!([5]), json!(null), json!("5 N N")]
    {
        let e = serde_json::from_value::<ForceQuantity>(wrong.clone()).map_or_else(|e| e.to_string(), |v| panic!("{wrong} read as {v:?}"));
        assert!(e.contains("number"), "{e}");
    }
}
