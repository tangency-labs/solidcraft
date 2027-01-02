use super::*;
use cad_geom::det::DetMath;

/// Two bars of radius 13 and length 80 from one point, 15 degrees apart, shelled 2 with their four end
/// faces open (#41434): the hollow's bars overlap at the ends up to 15.66 degrees. At 17 they stand apart
/// there, in a wall the outer bars share, and the shell was refused.
fn two_bars() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 13, "height": 80, "axis": [0, 0, 1], "body_name": "P"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, 0], "radius": 13, "height": 80, "axis": leaning(15.0), "operation": "join", "targets": ["P"]}),
    );
    // A point in each end face, on either side of the line x = 80 tan(7.5 degrees) = 10.53 the ends share.
    let (sin, cos) = 15.0_f64.to_radians().det_sin_cos();
    let line = 80.0 * (1.0 - cos) / sin;
    let mut faces = Vec::new();
    for x in [(line - 13.0) / 2.0, (line + 13.0) / 2.0] {
        faces.push([x, 0.0, 80.0]);
        faces.push([80.0 * sin - x * cos, 0.0, 80.0 * cos + x * sin]);
    }
    run(&mut s, "solid.shell", json!({"body": "P", "thickness": 2, "faces": faces}));
    s
}

fn leaning(degrees: f64) -> [f64; 3] {
    let (sin, cos) = degrees.to_radians().det_sin_cos();
    [sin, 0.0, cos]
}

/// The volume, and the names of the faces.
fn part(s: &mut Session, when: &str) -> (f64, Vec<String>) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
    let faces = run(s, "model.faces", json!({"body": "P"}));
    let names = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_owned()).collect();
    let measured = run(s, "inspect.measure", json!({"bodies": ["P"]}));
    (measured["bodies"][0]["volume_mm3"].as_f64().unwrap(), names)
}

fn turned_to(s: &mut Session, degrees: f64) {
    run(s, "timeline.edit", json!({"feature": 2, "set": {"axis": leaning(degrees)}}));
}

/// The shell follows the angle past 15.66 degrees and back. By hand (two joined bars less two joined
/// inner ones that start 2 up, integrated apart from the kernel) it holds 16523.603, 17216.799 and
/// 17613.595 mm³ at 15, 17 and 18 degrees. Its inner walls have the names a shell gives them: after the
/// face each lies inside.
#[test]
fn a_shell_of_two_bars_follows_their_angle_past_where_the_hollows_ends_part() {
    let mut s = two_bars();
    for (degrees, want) in [(15.0, 16523.6034), (17.0, 17216.7991), (18.0, 17613.5953), (15.0, 16523.6034)] {
        turned_to(&mut s, degrees);
        let (volume, names) = part(&mut s, &format!("{degrees} degrees"));
        assert!((volume - want).abs() < 1e-3, "{degrees} degrees: {volume} against {want}");
        for inner in ["F3:inner(F1:bottom)", "F3:inner(F2:bottom)", "F3:inner(F1:side#[F1:bottom,F2:side])"] {
            assert!(names.iter().any(|n| n == inner), "{degrees} degrees: no {inner} in {names:?}");
        }
        assert!(names.iter().any(|n| n.starts_with("F3:inner(F2:side")), "{degrees} degrees: {names:?}");
    }
}

/// A fillet of 0.3 on an edge of the hollow, the rim of the first bar's inner bottom and the rim of its
/// opening, stays on that edge as the angle goes from 15 degrees to 17 and back, and to 17 again. It adds
/// or takes no more than its section all round the inner bar, (1 - pi/4) 0.3² 2 pi 11 = 1.335 mm³, which the
/// second bar cuts short.
#[test]
fn a_fillet_on_an_edge_of_the_hollow_stays_when_the_ends_part() {
    for (edge, what, adds) in [([-11.0, 0.0, 2.0], "F3:inner(F1:bottom)", true), ([-11.0, 0.0, 80.0], "F1:top", false)] {
        let mut s = two_bars();
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": 0.3}));
        let mut at_15 = None;
        for (degrees, plain) in [(15.0, 16523.6034), (17.0, 17216.7991), (15.0, 16523.6034), (17.0, 17216.7991)] {
            turned_to(&mut s, degrees);
            let when = format!("the fillet at {what}, {degrees} degrees");
            let (volume, names) = part(&mut s, &when);
            let change = if adds { volume - plain } else { plain - volume };
            assert!((0.3..1.336).contains(&change), "{when}: {volume} against {plain} without it");
            let on_it = names.iter().any(|n| n.starts_with(&format!("F4:blend({what}")) && n.contains("F3:inner(F1:side"));
            assert!(on_it, "{when}: {names:?}");
            if degrees < 16.0 {
                let first = *at_15.get_or_insert(volume);
                assert!((volume - first).abs() < 1e-6, "{when}: {volume}, {first} before");
            }
        }
    }
}
