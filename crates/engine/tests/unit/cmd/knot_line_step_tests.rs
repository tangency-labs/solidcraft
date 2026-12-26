//! Parts refused because an intersection curve was moved on by a few tolerances past a surface's
//! side or on to a crease, where it could have ended (#37196, #38789). Other parts need that, so a
//! refused operation is done once more without it. The last test is one that builds only with it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

/// The volume and the number of faces of the one body `commands` make, valid.
fn made(commands: &[(&str, Value)]) -> (f64, u64) {
    let mut s = crate::session();
    for (cmd, p) in commands {
        s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
    }
    let m = s.execute("inspect.measure", &json!({})).unwrap();
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1);
    let name = bodies[0]["name"].as_str().unwrap().to_owned();
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body(&name).unwrap().body);
    assert!(check.ok(), "{check:?}");
    (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap())
}

/// As 0.70.0 and 0.71.0 build it: `volume` to a part in a million, and the faces.
fn is_made(commands: &[(&str, Value)], volume: f64, faces: u64) {
    let (got, count) = made(commands);
    assert!((got - volume).abs() < 1e-6 * volume, "{got} against {volume}");
    assert_eq!(count, faces);
}

/// The wall's top is a spline with two dips; the round at its foot runs up to them.
#[test]
fn a_foot_round_under_a_wavy_top_is_built() {
    let commands = [
        (
            "solid.box",
            json!({"length": 22.23554697299431, "width": 46.70407842101173, "height": 2, "corner": [-3.5265469729943115, -23.352039210505865, -2], "operation": "new", "body_name": "A"}),
        ),
        ("sketch.create", json!({"plane": "YZ", "name": "T", "offset": -3.5265469729943115})),
        (
            "sketch.spline.fit_point",
            json!({"points": [[-23.352, 10.893], [-17.514, 10.385], [-11.676, 6.347], [-5.838, 9.114], [0.0, 10.865], [5.838, 9.114], [11.676, 6.347], [17.514, 10.385], [23.352, 10.893]]}),
        ),
        ("sketch.line", json!({"points": [[23.352, 10.893], [23.352039210505865, -1], [-23.352039210505865, -1], [-23.352, 10.893]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "T", "distance": 3.5265469729943115, "operation": "join", "targets": ["A"]})),
        ("solid.fillet", json!({"edges": [[0, 0, 0]], "radius": 6.709, "body": "A"})),
    ];
    solidcraft_kernel::rigor::following_designs(|| is_made(&commands, 4_042.836_645_7, 13));
}

/// A loft from a pentagon to two ellipse-like splines, open at the top.
#[test]
fn a_loft_from_a_pentagon_to_ovals_is_shelled() {
    let commands = [
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0.0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S0"})),
        (
            "sketch.line",
            json!({"points": [[1.3003436334474193e-16, 2.123622311923355], [-2.0196848379044856, 0.6562353840181323], [-1.2482338763877945, -1.7180465399798095], [1.1986524283112097, -1.71804653997981], [2.019684837904486, 0.6562353840181316]], "closed": true}),
        ),
        ("sketch.finish", json!({})),
        (
            "sketch.create",
            json!({"plane": {"origin": [-0.13106556703821892, 0, 1.2296647297887997], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S1"}),
        ),
        (
            "sketch.spline.fit_point",
            json!({"points": [[1.5368595362787767, 0.0], [1.0867237998339359, 0.9184978985461724], [9.410550559214447e-17, 1.2989521851351842], [-1.0867237998339359, 0.9184978985461725], [-1.5368595362787767, 1.5907576357712635e-16], [-1.086723799833936, -0.9184978985461724], [-2.823165167764334e-16, -1.2989521851351842], [1.0867237998339356, -0.9184978985461727], [1.5368595362787767, 0.0]]}),
        ),
        ("sketch.finish", json!({})),
        (
            "sketch.create",
            json!({"plane": {"origin": [-0.018564911601940737, 0, 2.4593294595775994], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S2"}),
        ),
        (
            "sketch.spline.fit_point",
            json!({"points": [[2.7603744813513886, 0.0], [1.951879514377866, 1.2697048710598422], [1.6902418865175067e-16, 1.795633848864011], [-1.9518795143778658, 1.2697048710598424], [-2.7603744813513886, 2.199017245451953e-16], [-1.9518795143778664, -1.2697048710598422], [-5.07072565955252e-16, -1.795633848864011], [1.9518795143778656, -1.2697048710598426], [2.7603744813513886, 0.0]]}),
        ),
        ("sketch.finish", json!({})),
        ("solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "operation": "new", "body_name": "B"})),
        ("solid.shell", json!({"faces": [[0.007435088398059262, 0.02, 2.4593294595775994]], "thickness": 0.2947474379719439})),
    ];
    solidcraft_kernel::rigor::following_designs(|| is_made(&commands, 9.434_289, 13));
}

/// #39512: a ring with a flat cut, moved straight. Its faces almost touch along the bottom, and a
/// step past a face's side ended 0.001 mm beside the curve.
#[test]
fn a_cut_ring_is_swept_straight() {
    let commands = [
        ("solid.torus", json!({"center": [0, 0, 0], "major": 9.121, "minor": 3.597, "body_name": "T"})),
        (
            "solid.cylinder",
            json!({"base": [0, 0, 2.427], "axis": [0, 0, 1], "radius": 13.718, "height": 5.5969999999999995, "operation": "cut", "targets": ["T"]}),
        ),
        (
            "solid.solid_sweep",
            json!({"motion": "slide", "direction": [0.8679472097976225, -0.49665646175653627, 0], "distance": 10.6001, "tool": "T", "body_name": "S"}),
        ),
        ("solid.remove", json!({"bodies": ["T"]})),
    ];
    is_made(&commands, 4295.604764241775, 10);
}

/// #39512: a whole ring, moved straight. A curve there ends on the side of one face, inside the
/// other, and its end was moved as if it were on both.
#[test]
fn a_ring_is_swept_straight() {
    let commands = [
        ("solid.torus", json!({"center": [0, 0, 0], "major": 5.03, "minor": 2.9, "body_name": "T"})),
        (
            "solid.solid_sweep",
            json!({"motion": "slide", "direction": [-0.0428715174567366, 0.9990805938416364, 0], "distance": 6.2178, "tool": "T", "body_name": "S"}),
        ),
        ("solid.remove", json!({"bodies": ["T"]})),
    ];
    is_made(&commands, 1501.6809484426515, 10);
}

/// A loft from a circle to a small slot, with a wall of 2.95 mm.
#[test]
fn a_loft_from_a_circle_to_a_small_slot_is_shelled_with_a_thick_wall() {
    let commands = [
        ("sketch.create", json!({"plane": "XY", "name": "S0"})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 11.2})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "XY", "name": "S1", "offset": 10.1})),
        ("sketch.line", json!({"points": [[-3.46, -5.89], [3.46, -5.89]]})),
        ("sketch.arc.three_point", json!({"start": [3.46, -5.89], "through": [9.35, 0], "end": [3.46, 5.89]})),
        ("sketch.line", json!({"points": [[3.46, 5.89], [-3.46, 5.89]]})),
        ("sketch.arc.three_point", json!({"start": [-3.46, 5.89], "through": [-9.35, 0], "end": [-3.46, -5.89]})),
        ("sketch.finish", json!({})),
        ("solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}], "operation": "new", "body_name": "A"})),
        ("solid.shell", json!({"faces": [[0.1, 0.1, 0], [0.1, 0.1, 10.1]], "thickness": 2.95})),
    ];
    is_made(&commands, 1594.4176569, 10);
}

/// Review of #39634: a slot lofted to a polygon, which builds only where the curve goes on. Its
/// volume runs smoothly over walls from 1.9 to 2.1 mm.
#[test]
fn a_loft_from_a_slot_to_a_polygon_is_shelled() {
    let commands = [
        ("sketch.create", json!({"name": "S0", "plane": {"origin": [0.12618394836584101, 0, 0.0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})),
        ("sketch.line", json!({"points": [[-2.96647557177024, -4.4491667850932926], [2.96647557177024, -4.4491667850932926]]})),
        (
            "sketch.arc.three_point",
            json!({"start": [2.96647557177024, -4.4491667850932926], "through": [7.415642356863533, 0], "end": [2.96647557177024, 4.4491667850932926]}),
        ),
        ("sketch.line", json!({"points": [[2.96647557177024, 4.4491667850932926], [-2.96647557177024, 4.4491667850932926]]})),
        (
            "sketch.arc.three_point",
            json!({"start": [-2.96647557177024, 4.4491667850932926], "through": [-7.415642356863533, 0], "end": [-2.96647557177024, -4.4491667850932926]}),
        ),
        ("sketch.finish", json!({})),
        (
            "sketch.create",
            json!({"name": "S1", "plane": {"origin": [0.06328727083729846, 0, 10.89902545794596], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}),
        ),
        (
            "sketch.line",
            json!({"points": [[-3.958477630725304e-05, 10.776631087363238], [-8.425534139748596, 6.719088632740429], [-10.506429637915385, -2.398064606766041], [-4.6757693266245814, -9.70942628577443], [4.675840655926775, -9.709391935392917], [10.506447254798173, -2.3979874221594], [8.425484778339921, 6.719150529989118], [-3.958477630725304e-05, 10.776631087363238]]}),
        ),
        ("sketch.finish", json!({})),
        ("solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}], "operation": "new", "body_name": "B"})),
        (
            "solid.shell",
            json!({"faces": [[0.18868622826627193, 0.12264604837307674, 10.89902545794596], [0.18868622826627193, 0.12264604837307674, 0]], "thickness": 1.981}),
        ),
    ];
    let (volume, faces) = made(&commands);
    assert!((volume - 1038.410).abs() < 1e-2, "{volume}");
    assert_eq!(faces, 18);
}
