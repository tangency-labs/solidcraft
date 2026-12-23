//! Offset Face on the top of a bent sheet: the round of each bend that rolls on the top follows it.

use super::*;

/// The volume of the only body and its number of faces.
fn sheet(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let b = &m["bodies"][0];
    (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
}

/// A sheet `t` thick and 50 wide, flat for 30, bent up at one end and down at the other with `r`
/// inside, each leg 18 long; the flat's top is moved in by `d`. The up bend's inside round and the
/// down bend's outside round go with the top, so the section loses `d` over the 30, over `r` at the
/// up bend and over `r + t` at the down bend. From some depth on it was refused ("its offset's
/// loops cross"): each bend's inside corner, sharp until its round is back, reaches past the round
/// outside it, and the two bends have that round on opposite sides of the sheet.
#[test]
fn the_top_of_a_sheet_bent_up_and_down_moves_in_by_most_of_its_thickness() {
    let half = 0.5_f64.sqrt();
    for (t, r) in [(2.5, 2.5), (3.0, 3.0), (1.0, 1.0), (2.0, 3.0)] {
        for share in [0.3, 0.6, 0.8, 0.9] {
            let (d, big) = (share * t, r + t);
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
            let mut line = |points: Value| run(&mut s, "sketch.line", json!({"points": points}));
            line(json!([[0, 0], [30, 0]]));
            line(json!([[30.0 + big, big], [30.0 + big, big + 18.0], [30.0 + r, big + 18.0], [30.0 + r, big]]));
            line(json!([[30, t], [0, t]]));
            line(json!([[-big, -r], [-big, -r - 18.0], [-r, -r - 18.0], [-r, -r]]));
            let mut arc = |start: [f64; 2], end: [f64; 2], through: [f64; 2]| {
                run(&mut s, "sketch.arc.three_point", json!({"start": start, "end": end, "through": through}));
            };
            arc([30.0, 0.0], [30.0 + big, big], [30.0 + big * half, big - big * half]);
            arc([30.0 + r, big], [30.0, t], [30.0 + r * half, big - r * half]);
            arc([0.0, t], [-big, -r], [-big * half, big * half - r]);
            arc([-r, -r], [0.0, 0.0], [-r * half, r * half - r]);
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 50, "body_name": "B"}));
            let (whole, faces) = sheet(&mut s);
            run(&mut s, "solid.offset_face", json!({"faces": [[15, 25, -t]], "distance": -d}));
            let (volume, now) = sheet(&mut s);
            let want = whole - 50.0 * (30.0 + r + big) * d;
            assert!(rel(volume, want) < 1e-6 && now == faces, "{t} {r} {d}: {volume} with {now} faces, against {want} with {faces}");
        }
    }
}
