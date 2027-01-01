use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_kernel::api::record::Vec3;

use super::MatchSurfaceParams;
use crate::Session;
use crate::schema::features::FeatureResult;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Two points on the cylinder's straight vertical wall seam, as the command's own tests pick it.
fn picks(s: &Session) -> Vec<Vec3> {
    let boss = s.world_state().ok().and_then(|st| st.body("Boss").map(|b| b.body.clone())).unwrap_or_else(|| panic!("no Boss"));
    let e = boss
        .edges(boss.size() * 1e-2)
        .unwrap_or_default()
        .into_iter()
        .find(|e| e.length > 25.0 && (e.mid.x.det_hypot(e.mid.y) - 10.0).abs() < 0.05 && e.mid.z > 5.0 && e.mid.z < 25.0)
        .unwrap_or_else(|| panic!("the cylinder has a straight vertical wall seam"));
    let (a, b) = (e.points.first().copied().unwrap_or(e.mid), e.points.last().copied().unwrap_or(e.mid));
    vec![a + (b - a) * 0.25, a + (b - a) * 0.75]
}

/// A cylinder `Boss` of radius 10, 30 high, and a cylindrical surface `Skirt` of radius 11 from
/// the cylinder's wall seam round 60 degrees, as in the command's own tests: a point on the skirt.
fn boss_and_skirt(s: &mut Session) -> [f64; 3] {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Round", "distance": 30, "body_name": "Boss"}));
    let seam = picks(s)[0];
    let a = seam.y.det_atan2(seam.x);
    let at = |t: f64| json!([11.0 * t.det_cos(), 11.0 * t.det_sin()]);
    run(s, "sketch.create", json!({"plane": "XY", "name": "Skirt sketch"}));
    let arc = run(s, "sketch.arc.three_point", json!({"start": at(a), "end": at(a + 60f64.to_radians()), "through": at(a + 30f64.to_radians())}))
        ["created"]["curves"][0]
        .clone();
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "Skirt sketch", "curves": [arc], "distance": 30, "body_name": "Skirt"}));
    let mid = a + 30f64.to_radians();
    [11.0 * mid.det_cos(), 11.0 * mid.det_sin(), 15.0]
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<MatchSurfaceParams>(),
        &["body", "edges", "faces", "keep_other_faces", "name", "order", "participants", "plane", "target"],
    );
}

/// A call that fails today gets the same message in strict. The handler looks both bodies up
/// before it reads the picks, so each call runs on a design with two (a missing `edges` is left
/// out: strict says it is required, the handler what it must list).
#[test]
fn strict_keeps_todays_errors() {
    let many = vec![[0, 0, 0]; 10_001];
    let faces = vec![[0, 0, 0]; 65];
    let e = json!([[0, 0, 0]]);
    let mut base = crate::session();
    run(&mut base, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "B"}));
    run(&mut base, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [10, 0, 0], "body_name": "T"}));
    let cases = [
        json!({"target": "T", "edges": e}),
        json!({"body": 5, "target": "T", "edges": e}),
        json!({"body": "Nope", "target": "T", "edges": e}),
        json!({"body": "B", "edges": e}),
        json!({"body": "B", "target": [], "edges": e}),
        json!({"body": "B", "target": "Nope", "edges": e}),
        json!({"body": "B", "target": "T", "faces": faces, "edges": e}),
        json!({"body": "B", "target": "T", "edges": []}),
        json!({"body": "B", "target": "T", "edges": null}),
        json!({"body": "B", "target": "T", "edges": 5}),
        json!({"body": "B", "target": "T", "edges": [[1, 2]]}),
        json!({"body": "B", "target": "T", "edges": many}),
        json!({"body": "B", "target": "T", "edges": e, "order": "g5"}),
        json!({"body": "B", "target": "T", "edges": e, "order": "g0"}),
        json!({"body": "B", "target": "T", "edges": e, "order": null}),
        json!({"body": "B", "target": "T", "edges": e, "order": 2}),
        json!({"body": "B", "target": "T", "edges": e}),
    ];
    crate::run_parallel(cases.len(), |i| {
        let p = &cases[i];
        let error = |level: ParamCheck| {
            let mut s = base.scratch();
            s.param_check = level;
            s.execute("surface.match", p).err().map(|e| e.to_string())
        };
        let off = error(ParamCheck::Off);
        assert!(off.is_some(), "{p} should fail today");
        assert_eq!(error(ParamCheck::Strict), off, "{p}");
    });
}

/// #10981: a match replies with `FeatureResult`, in Warn without warnings for good calls (the
/// body's first face, and a picked face with every other key) and with them for a misspelt key;
/// strict refuses a face point the handler would drop.
#[test]
fn a_match_replies_with_the_feature_result() {
    let schema = output_schema_for::<FeatureResult>();
    let matches = |r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    let mut base = crate::schema::tests::session_at(ParamCheck::Warn);
    let on_skirt = boss_and_skirt(&mut base);
    let chain = picks(&base);
    crate::run_parallel(4, |i| match i {
        0 => {
            let mut s = base.scratch();
            s.param_check = ParamCheck::Warn;
            let r = run(&mut s, "surface.match", json!({"body": "Skirt", "target": "Boss", "edges": chain, "order": "G2"}));
            matches(&r, false);
            assert_eq!(r["changed_bodies"], json!(["Skirt"]), "{r}");
        }
        1 => {
            let mut s = base.scratch();
            s.param_check = ParamCheck::Warn;
            let r = run(
                &mut s,
                "surface.match",
                json!({"body": "Skirt", "faces": [on_skirt], "target": "Boss", "edges": chain, "order": "g1", "name": "Seam", "participants": ["*"]}),
            );
            matches(&r, false);
            assert_eq!(r["name"], "Seam", "{r}");
        }
        2 => {
            let mut s = base.scratch();
            s.param_check = ParamCheck::Warn;
            matches(&run(&mut s, "surface.match", json!({"body": "Skirt", "target": "Boss", "edges": chain, "ordr": "g3"})), true);
        }
        _ => {
            let mut s = base.scratch();
            s.param_check = ParamCheck::Strict;
            let error = s.execute("surface.match", &json!({"body": "Skirt", "faces": [on_skirt, [1, 2]], "target": "Boss", "edges": chain}));
            let error = error.err().map(|e| e.to_string());
            assert!(error.as_deref().is_some_and(|e| e.contains("`faces` must be a list of points")), "{error:?}");
        }
    });
}

/// `surface-match-x12-0.69.0.sc` and `surface-match-x10-0.69.0.sc` were saved by the SolidCraft
/// 0.69.0 release CLI for #34799's 20 x 20 plate matched to a y-parallel target at x = 12 and
/// x = 10, where 0.69.0 twisted side y = 0 onto the target (184.001 mm² and 183.097 mm²).
/// Opened now with `offset-surface-match-aligned-side.txt` active:
/// - `x = 12` shows the saved twisted face, reports `"plate came out differently"` with Undo,
///   keeps it as saved, and Undo switches to the rebuilt face with side `x = 20` moved to `x = 12`.
/// - `x = 10` shows the saved twisted face, reports `"plate came out differently"` while keeping
///   it as saved, and records the new ambiguous-midpoint refusal on `Match1`.
#[test]
fn surface_matches_saved_by_0_69_0_report_rebuilt_side_and_midpoint_refusal() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    let measure_plate = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["plate"]}))["bodies"][0].clone();
        let area = m["area_mm2"].as_f64().unwrap();
        let x_max = m["bbox"]["max"][0].as_f64().unwrap();
        let y_max = m["bbox"]["max"][1].as_f64().unwrap();
        (area, x_max, y_max)
    };

    crate::run_parallel(2, |i| {
        if i == 0 {
            // x = 12: saved twisted (184.000958 mm²), rebuilt moves side x = 20 to x = 12.
            let mut s12 = crate::session();
            s12.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
            run(&mut s12, "doc.open", json!({"path": fixtures.join("surface-match-x12-0.69.0.sc")}));
            let (saved12, saved_xmax12, _) = measure_plate(&mut s12);
            assert!((saved12 - 184.0009576610291).abs() < 1e-4 && saved_xmax12 > 19.9, "shown as 0.69.0 saved: area={saved12} xmax={saved_xmax12}");
            let said12 = s12.settle_recheck(true).join(" ");
            assert!(said12.contains("plate came out differently") && said12.contains("Undo"), "{said12}");
            let (kept12, _, _) = measure_plate(&mut s12);
            assert!((kept12 - saved12).abs() < 1e-5, "kept as saved: {kept12} vs {saved12}");
            run(&mut s12, "edit.undo", json!({}));
            let (rebuilt12, xmax12, ymax12) = measure_plate(&mut s12);
            assert!(
                rebuilt12 > 290.0 && xmax12 <= 12.1 && ymax12 <= 25.1,
                "rebuilt x=12 should move side x=20: area={rebuilt12} xmax={xmax12} ymax={ymax12}"
            );
        } else {
            // x = 10: saved twisted (183.097040 mm²), now refused as ambiguous midpoint.
            let mut s10 = crate::session();
            s10.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
            run(&mut s10, "doc.open", json!({"path": fixtures.join("surface-match-x10-0.69.0.sc")}));
            let (saved10, _, _) = measure_plate(&mut s10);
            assert!((saved10 - 183.09704007891688).abs() < 1e-4, "shown as 0.69.0 saved: area={saved10}");
            let said10 = s10.settle_recheck(true).join(" ");
            assert!(said10.contains("plate came out differently"), "{said10}");
            let (kept10, _, _) = measure_plate(&mut s10);
            assert!((kept10 - saved10).abs() < 1e-5, "kept as saved: {kept10} vs {saved10}");
            let match_id = s10.doc.features.iter().find(|f| f.name == "Match1").unwrap().id;
            let err10 = s10.model.result(match_id).and_then(|r| r.error.as_deref()).unwrap_or("");
            assert!(err10.contains("equally close"), "expected ambiguous refusal on Match1, got: {err10:?}");
        }
    });
}
