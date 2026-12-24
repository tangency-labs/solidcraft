use super::*;
use solidcraft_derive::json;

/// #38420: a box joined to a tube whose bore is chamfered at both rims, the box's side 0.00002
/// past the bore's wall. 0.70.0 built it; it was then refused as not a closed solid. By hand: the
/// tube less its two chamfers, plus the box, less what both hold (the box's strip of the ring, by
/// circle segments, over the box's height).
#[test]
fn a_box_a_hair_past_a_chamfered_bore_joins() {
    let mut s = Session::default();
    for (command, params) in [
        (
            "solid.cylinder",
            json!({"base": [0, 0, -32.706753594840734], "axis": "Z", "radius": 13.712664410468232, "height": 32.706753594840734, "operation": "new", "body_name": "T"}),
        ),
        (
            "solid.cylinder",
            json!({"base": [0, 0, -37.706753594840734], "axis": "Z", "radius": 8.583062867207797, "height": 42.706753594840734, "operation": "cut", "targets": ["T"]}),
        ),
        (
            "solid.chamfer",
            json!({"edges": [[-5.149837720324678, 6.866450293766238, -32.706753594840734], [-5.149837720324678, 6.866450293766238, 0]], "distance": 0.2419697856441168}),
        ),
        (
            "solid.box",
            json!({"corner": [-16.455197292561877, 8.583043086863999, -21.96541447404951], "length": 32.910394585123754, "width": 4.934893164895673, "height": 14.700604008337102, "operation": "new", "body_name": "B"}),
        ),
        ("solid.combine", json!({"target": "T", "tools": ["B"], "operation": "join"})),
    ] {
        run(&mut s, command, params);
    }
    let bodies = run(&mut s, "inspect.measure", json!({}))["bodies"].clone();
    assert_eq!(bodies.as_array().unwrap().len(), 1);
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((got - 13_021.387_8).abs() < 1e-3, "{got}");
}
