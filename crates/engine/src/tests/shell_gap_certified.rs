use super::*;

/// A box 50 x 33 x 17 whose top edge along y is rounded 3, 3.4952 and 4.98, with a pocket cut down
/// through the point where the middle ball touches the top; shelled to a wall of 0.7, open at the
/// far side. The fast run measures the offsets of two faces apart at a corner and the certified run
/// builds the shell, so the fast run's refusal is not the last word (#38694).
///
/// The volume is the part's less its cavity's, made apart: the box inside the walls, its edge
/// rounded by the same balls 0.7 smaller, less the pocket grown by 0.7.
#[test]
fn a_shell_the_fast_run_parts_at_a_corner_is_left_to_the_certified_run() {
    let ([x, y, z], wall, at) = ([50.0, 33.0, 17.0], 0.7, 0.25265);
    let radii = [3.0, 3.4952, 4.98];
    let round = |s: &mut Session, body: &str, edge: [f64; 3], start: [f64; 3], [first, middle, last]: [f64; 3], at: f64| {
        let law = json!({"edges": [edge], "radius": first, "type": "variable", "radius2": last, "start": start, "mid": [[at, middle]], "smooth": false, "body": body});
        run(s, "solid.fillet", law);
    };
    let block = |s: &mut Session, corner: [f64; 3], size: [f64; 3], rest: serde_json::Value| {
        let mut block = json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2]});
        for (key, value) in rest.as_object().into_iter().flatten() {
            block[key] = value.clone();
        }
        run(s, "solid.box", block);
    };
    let (pocket, size) = ([radii[1], 2.7802752195910525, 11.196195482783509], [7.0, 8.484585678621762, 17.0]);

    let mut s = Session::default();
    block(&mut s, [0.0; 3], [x, y, z], json!({"operation": "new", "body_name": "A"}));
    round(&mut s, "A", [0.0, y / 2.0, z], [0.0, 0.0, z], radii, at);
    block(&mut s, pocket, size, json!({"operation": "cut", "targets": ["A"]}));
    let part = volume(&mut s);

    // The radius where the cavity's end walls stand, on the law's two straight pieces.
    let first = radii[0] + (radii[1] - radii[0]) * (wall / y) / at;
    let last = radii[2] - (radii[2] - radii[1]) * (wall / y) / (1.0 - at);
    let mut c = Session::default();
    let inner = [x - wall, y - 2.0 * wall, z - 2.0 * wall];
    block(&mut c, [wall; 3], inner, json!({"operation": "new", "body_name": "K"}));
    let top = z - wall;
    let middle = (at * y - wall) / inner[1];
    round(&mut c, "K", [wall, y / 2.0, top], [wall, wall, top], [first - wall, radii[1] - wall, last - wall], middle);
    let grown = [pocket.map(|p| p - wall), size.map(|w| w + 2.0 * wall)];
    block(&mut c, grown[0], grown[1], json!({"operation": "cut", "targets": ["K"]}));
    let want = part - volume(&mut c);

    run(&mut s, "solid.shell", json!({"body": "A", "faces": [[x, y / 2.0, 5.1]], "thickness": wall}));
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-3, "{got}, want {want}");
}
