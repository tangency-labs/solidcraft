use super::*;
use solidcraft_derive::json;

/// #37439: a box that cuts or meets a twisted leg standing on a plate, its front a hair off the
/// plate's back and its floor a hair below the plate's top. 0.69.0 built all twelve; the gap
/// between the two level planes then made the boolean finer than the leg's sides close to, and it
/// was refused.
#[test]
fn a_box_a_hair_off_a_plates_edge_two_ways_cuts_the_leg_on_it() {
    // the leg's top, 20 mm above its foot: turned by 5 and by -3 degrees
    const TWISTED_ON: [[f64; 2]; 4] =
        [[4.185522101, 1.34538916], [34.071363044, -1.269283122], [35.814477899, 18.65461084], [5.928636956, 21.269283122]];
    const TWISTED_BACK: [[f64; 2]; 4] =
        [[5.543916541, -0.771334691], [35.502802584, 0.798743996], [34.456083459, 20.771334691], [4.497197416, 19.201256004]];
    // the leg, the operation, the box's offset back and up, where it starts and ends, the volume
    let cases = [
        (TWISTED_ON, "cut", 0.0000005, -0.000015, [8.0, 32.0], 19_820.311_42),
        (TWISTED_BACK, "cut", 0.0000005, -0.000015, [8.0, 32.0], 19_856.246_981),
        (TWISTED_ON, "cut", 0.0000005, -0.00005, [12.0, 26.0], 19_855.771_682),
        (TWISTED_BACK, "cut", 0.0000005, -0.00005, [8.0, 32.0], 19_856.246_981),
        (TWISTED_ON, "cut", -0.0000005, -0.000015, [8.0, 32.0], 19_820.311_18),
        (TWISTED_ON, "intersect", -0.0000005, -0.000015, [8.0, 32.0], 64.467_612),
        (TWISTED_ON, "cut", -0.0000005, -0.00005, [10.0, 30.0], 19_839.788_901),
        (TWISTED_ON, "cut", -0.0000005, -0.00005, [12.0, 26.0], 19_855.771_522),
        (TWISTED_ON, "cut", -0.0000005, -0.00005, [8.0, 32.0], 19_820.311_18),
        (TWISTED_ON, "intersect", -0.0000005, -0.00005, [10.0, 30.0], 44.989_892),
        (TWISTED_ON, "intersect", -0.0000005, -0.00005, [12.0, 26.0], 29.007_27),
        (TWISTED_ON, "intersect", -0.0000005, -0.00005, [8.0, 32.0], 64.467_612),
    ];
    let mut wrong = Vec::new();
    for (top, operation, back, up, [from, to], volume) in cases {
        let mut s = Session::default();
        let mut outline = |name: &str, z: f64, mut points: Vec<[f64; 2]>| {
            points.push(points[0]);
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
            run(&mut s, "sketch.line", json!({"points": points}));
            run(&mut s, "sketch.finish", json!({}));
        };
        outline("B", 0.0, vec![[0.0, 0.0], [40.0, 0.0], [40.0, 19.0], [30.0, 20.0], [10.0, 20.0], [0.0, 19.0]]);
        outline("L0", 10.0, vec![[5.0, 0.0], [35.0, 0.0], [35.0, 20.0], [5.0, 20.0]]);
        outline("L1", 30.0, top.to_vec());
        run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": 10, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "L0"}, {"sketch": "L1"}], "operation": "join", "targets": ["P"]}));
        let tool = json!({
            "corner": [from, 20.0 + back, 10.0 + up], "length": to - from, "width": 8, "height": 25.0 - up,
            "operation": operation, "targets": ["P"]
        });
        let got = match s.execute("solid.box", &tool) {
            Ok(_) => run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap(),
            Err(e) => {
                wrong.push(format!("{operation} {back} {up} {from}: {e}"));
                continue;
            }
        };
        if (got - volume).abs() >= 2e-3 {
            wrong.push(format!("{operation} {back} {up} {from}: {got}, not {volume}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
