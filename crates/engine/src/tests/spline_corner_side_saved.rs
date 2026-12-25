use super::*;

/// Where the points of the sketch `name` are, once it is solved.
#[track_caller]
fn solved(s: &mut Session, when: &str, name: &str) -> std::collections::BTreeMap<String, [f64; 2]> {
    let m = run(s, "sketch.inspect", json!({"sketch": name}));
    assert_eq!(m["status"], "solved", "{when}, {name}: {m}");
    let at = |p: &Value| [p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap()];
    m["points"].as_array().unwrap().iter().map(|p| (p["id"].as_str().unwrap().to_owned(), at(p))).collect()
}

/// The same place to a sketch: within the distance at which it joins curves. Not exactly the same, as
/// the solver takes any solution whose constraints hold to 1e-6.
#[track_caller]
fn near(when: &str, got: [f64; 2], want: [f64; 2]) {
    let same = |i: usize| (got[i] - want[i]).abs() < solidcraft_sketch::END_TOL;
    assert!(same(0) && same(1), "{when}: {got:?} against {want:?}");
}

/// #33568: `spline-corner-side-0.69.0.sc`, saved by SolidCraft 0.69.0, has two sketches, each with a
/// control spline of degree 1 (two straight legs and a corner, p1 p2 p3) and a point q held on it.
/// The parameter T has moved q past the corner, outside the bend, so the corner had to follow: at
/// T = 1 it lies on q. The ends of the spline are fixed in Held and free in Free.
///
/// Which side of the spline q is on is what changed. A saved q is on the spline, where the two sides
/// are the same, so the sketch stays as it is and nothing is said when the design is opened. Moved further out, q
/// takes the corner with it again. In Held that failed before: the solver was told the wrong side.
#[test]
fn a_point_held_on_a_spline_corner_saved_by_0_69_0_stays_and_can_still_be_moved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spline-corner-side-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    // Each sketch's first end, last end, q at T = 0, and how far q goes for each 1 of T.
    let sketches = [
        ("Held", [-9.692, -3.507], [-1.184, -13.331], [-4.056, -1.033], [5.377, 2.083]),
        ("Free", [3.055, 4.053], [0.436, -4.863], [-3.516, -3.571], [-2.992, -1.962]),
    ];
    let holds = |s: &mut Session, when: &str, t: f64| {
        for (name, first, last, start, step) in sketches {
            let at = solved(s, when, name);
            let q = [start[0] + t * step[0], start[1] + t * step[1]];
            for (point, want) in [("p1", first), ("p2", q), ("p3", last), ("q", q)] {
                near(&format!("{when}, {name} {point}"), at[point], want);
            }
        }
    };
    holds(&mut s, "shown as saved", 1.0);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
    run(&mut s, "timeline.compute_all", json!({}));
    holds(&mut s, "computed again", 1.0);
    for t in [1.5, 3.0] {
        run(&mut s, "parameters.change", json!({"name": "T", "expression": format!("{t} mm")}));
        holds(&mut s, &format!("T = {t}"), t);
    }
}
