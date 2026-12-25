use super::*;
use solidcraft_derive::json;

/// The plate `P`, up to where the leg's foot stands on it, and the leg lofted from foot to top: each
/// an outline and its height.
fn leg_on_a_plate(s: &mut Session, plate: (&[[f64; 2]], f64), foot: (&[[f64; 2]], f64), top: (&[[f64; 2]], f64)) {
    for (name, (points, z)) in [("B", plate), ("L0", foot), ("L1", top)] {
        let mut points = points.to_vec();
        points.push(points[0]);
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(s, "sketch.line", json!({"points": points}));
        run(s, "sketch.finish", json!({}));
    }
    run(s, "solid.extrude", json!({"sketch": "B", "distance": foot.1, "operation": "new", "body_name": "P"}));
    run(s, "solid.loft", json!({"sections": [{"sketch": "L0"}, {"sketch": "L1"}], "operation": "join", "targets": ["P"]}));
}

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
        let plate = [[0.0, 0.0], [40.0, 0.0], [40.0, 19.0], [30.0, 20.0], [10.0, 20.0], [0.0, 19.0]];
        leg_on_a_plate(&mut s, (&plate, 0.0), (&[[5.0, 0.0], [35.0, 0.0], [35.0, 20.0], [5.0, 20.0]], 10.0), (&top, 30.0));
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

/// #37439: 0.69.0 gave this plate and leg back whole, 104.981 mm3 too much, and said nothing. The
/// boolean that runs again after a refusal must not bring that back: the right volume (the plate and
/// the leg less the box, each level section clipped and integrated) or a refusal.
#[test]
fn a_cut_run_again_never_leaves_the_body_whole() {
    let mut s = Session::default();
    let plate = [
        [0.0, 0.0],
        [51.61142499213361, 0.0],
        [51.61142499213361, 18.807938365599195],
        [34.43650904726053, 19.797829858525468],
        [7.384079989706404, 19.797829858525468],
        [0.0, 18.807938365599195],
    ];
    let foot = [
        [3.1712453860232372, 7.864896478562614],
        [47.34209544836502, 7.864896478562614],
        [47.34209544836502, 19.797829858525468],
        [3.1712453860232372, 19.797829858525468],
    ];
    let top = [
        [5.834498003371586, 1.7423622876656575],
        [48.12419037779342, 14.495633009588218],
        [44.678842831016674, 25.920364049422425],
        [2.389150456594841, 13.167093327499863],
    ];
    leg_on_a_plate(&mut s, (&plate, 0.0), (&foot, 34.81282241527144), (&top, 50.5134299286111));
    let tool = json!({
        "corner": [7.384079989706404, 19.797824858525466, 34.81277241527144], "length": 27.052429057554125, "width": 11.87869791511528, "height": 18.840779016007595,
        "operation": "cut", "targets": ["P"]
    });
    if s.execute("solid.box", &tool).is_ok() {
        let got = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - 43_201.514_472).abs() < 7e-3, "{got}");
    }
}

/// The same with a post beside the leg, which the box meets too, but for the 1.63 mm of the post past the
/// box's end. The boolean run again takes both pieces: the leg's level sections clipped to the box and
/// integrated (52.0218 mm3) and the post's piece (82.7671 mm3).
#[test]
fn a_box_a_hair_off_two_ways_takes_the_post_beside_the_leg_too() {
    const SHARED: f64 = 134.788_967;
    let plate =
        [[0.0, 0.0], [50.3689, 0.0], [50.3689, 20.21343301318237], [42.3689, 21.21343301318237], [8.0, 21.21343301318237], [0.0, 20.21343301318237]];
    let foot = [
        [5.737534583601125, 2.5285308287352684],
        [30.640409755270994, 2.5285308287352684],
        [30.640409755270994, 21.21343301318237],
        [5.737534583601125, 21.21343301318237],
    ];
    let top = [
        [6.731261735331424, 1.31014279831545],
        [31.510172207976733, 3.7918332714406127],
        [29.64813244659329, 22.383723373562646],
        [4.869221973947978, 19.902032900437483],
    ];
    for operation in ["intersect", "cut"] {
        let mut s = Session::default();
        leg_on_a_plate(&mut s, (&plate, 0.0), (&foot, 21.386556209869887), (&top, 36.50238126259015));
        let post = json!({
            "corner": [38.0, 15.213433013182371, 21.386556209869887], "length": 6.0, "width": 7.48178831606975, "height": 12.784957598948044,
            "operation": "join", "targets": ["P"]
        });
        run(&mut s, "solid.box", post);
        let volume = |s: &mut Session| -> f64 {
            let measured = run(s, "inspect.measure", json!({}));
            measured["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum()
        };
        let whole = volume(&mut s);
        let tool = json!({
            "corner": [8.0, 21.21343201318237, 21.386541209869886], "length": 34.3689, "width": 14, "height": 15.178128622515816,
            "operation": operation, "targets": ["P"]
        });
        run(&mut s, "solid.box", tool);
        let right = if operation == "cut" { whole - SHARED } else { SHARED };
        let got = volume(&mut s);
        assert!((got - right).abs() < 2e-3, "{operation}: {got}, not {right}");
    }
}
