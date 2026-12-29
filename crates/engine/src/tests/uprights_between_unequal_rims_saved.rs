use super::*;

/// One closed body of `want` mm3, and no step with an error.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: f64) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["closed"] == true, "{when}: {m}");
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, want) < 1e-8, "{when}: {got} against {want}");
}

/// `upright-rounds-between-unequal-rims-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run
/// --save`): a 30 x 20 x 12 block with a 4 mm hole, its top rim rounded 5 mm, its bottom rim 2.5 mm,
/// then two of its uprights rounded `corner` = 5 mm in one Fillet. 0.76.0 took 10.8 % too much at
/// these uprights (#43664) and measured 6315.317119309248 mm3.
///
/// By hand, with `k = 1 - pi/4` and `t = 5/3 - pi/2`: the rims leave
/// `12 (600 - 4 pi) - 100 k (a^2 + b^2) + 4 t (a^3 + b^3)`. An upright rounded `r`, no smaller than
/// either rim, takes `k (r^2 (12 - a - b) + z(a) + z(b))`, where `z(q) = r^2 q - 2 r k q^2 + t q^3`
/// (as told at solidcore-ops' `uprights_between_rims`).
///
/// The design opens as saved, says that the body comes out differently, and keeps the saved one;
/// Undo shows the one built now. At `corner` = 6 mm it is the volume by hand too.
#[test]
fn uprights_between_unequal_rims_saved_by_0_76_0_are_kept_until_rebuilt() {
    use std::f64::consts::PI;
    let part = |r: f64| {
        let (a, b, k, t) = (5.0_f64, 2.5_f64, 1.0 - PI / 4.0, 5.0 / 3.0 - PI / 2.0);
        let zone = |q: f64| r * r * q - 2.0 * r * k * q * q + t * q * q * q;
        let rims = 12.0 * (600.0 - 4.0 * PI) - 100.0 * k * (a * a + b * b) + 4.0 * t * (a * a * a + b * b * b);
        rims - 2.0 * k * (r * r * (12.0 - a - b) + zone(a) + zone(b))
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/upright-rounds-between-unequal-rims-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 6_315.317_119_309;
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "built now", part(5.0));
    run(&mut s, "parameters.change", json!({"name": "corner", "expression": "6 mm"}));
    holds(&mut s, "at 6 mm", part(6.0));
}

/// `upright-rounds-as-large-as-the-smaller-rim-0.77.0.sc`, saved by SolidCraft 0.77.0: a 60 x 45 x 30
/// block, its top rim rounded 6 mm, its bottom rim 3 mm, then two of its uprights rounded
/// `corner` = 3 mm in one Fillet. 0.77.0 took 16 % too much at them and measured 78944.897028576 mm3
/// (#43664).
///
/// By hand as above; under the top rim, larger than the upright, the ball rolls on between the rim's
/// rounds and leaves off the integral at solidcore-ops' `rolled_under_a_rim`: 7.513335423702 mm3 at 3 mm and
/// 13.482866349686 mm3 at 4 mm. At 4 mm, between the two rims, the volume is the one by hand too.
#[test]
fn uprights_as_large_as_the_smaller_rim_saved_by_0_77_0_are_kept_until_rebuilt() {
    use std::f64::consts::PI;
    let part = |r: f64, under_the_top: f64| {
        let (a, b, k, t) = (6.0_f64, 3.0_f64, 1.0 - PI / 4.0, 5.0 / 3.0 - PI / 2.0);
        let rims = 81_000.0 - 210.0 * k * (a * a + b * b) + 4.0 * t * (a * a * a + b * b * b);
        let foot = k * (r * r * b - 2.0 * r * k * b * b + t * b * b * b);
        rims - 2.0 * (under_the_top + k * r * r * (30.0 - a - b) + foot)
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/upright-rounds-as-large-as-the-smaller-rim-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 78_944.897_028_576;
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "built now", part(3.0, 7.513335423702));
    run(&mut s, "parameters.change", json!({"name": "corner", "expression": "4 mm"}));
    holds(&mut s, "at 4 mm", part(4.0, 13.482866349686));
}
