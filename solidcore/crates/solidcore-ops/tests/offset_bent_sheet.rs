//! A bent sheet's face moved into the sheet: the bend's inside round follows it, the outside
//! round stays, and the sheet left is thinner on one side of the bend.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::{
    boolean, make_box, make_cylinder, offset_faces, pick, Body, BooleanOp, CheckLevel,
};

const WIDTH: f64 = 50.0;

/// A sheet `t` thick, 60 long and 30 high outside, bent square about `y` with the inside round
/// `r` and the outside one `r + t`: an L of two boxes, rounded.
fn sheet(t: f64, r: f64) -> Body {
    let flat = make_box([0.0, 0.0, 0.0], [60.0, WIDTH, t]).unwrap();
    let wall = make_box([60.0 - t, 0.0, 0.0], [t, WIDTH, 30.0]).unwrap();
    let body = boolean::boolean(flat, wall, BooleanOp::Union)
        .unwrap()
        .unwrap();
    for (at, size) in [([60.0 - t, t], r), ([60.0, 0.0], r + t)] {
        let edges = pick::edges(&body, &[[at[0], WIDTH / 2.0, at[1]]], 1e-6)
            .unwrap()
            .expect("the bend's edge");
        blend(&body, Blend::Round, &edges, &[size], &[], Corners::Filled).unwrap();
    }
    body
}

/// The top of `body`, the sheet of [`sheet`], at `z = t`, moved by `d`: the volume added.
fn added(body: &Body, t: f64, r: f64, d: f64) -> Result<f64, String> {
    let count = body.to_record().unwrap().1.faces.len();
    let before = body.volume(1e-10).unwrap();
    let order = body.to_record().unwrap().1;
    let top = body
        .face_at(&order, [10.0, WIDTH / 2.0, t], 1e-6)
        .unwrap()
        .expect("the top");
    offset_faces(body, &order, &[top], d).map_err(|e| e.to_string())?;
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{t} {r} {d}: {}", report.text);
    assert_eq!(
        body.to_record().unwrap().1.faces.len(),
        count,
        "{t} {r} {d}"
    );
    Ok(body.volume(1e-10).unwrap() - before)
}

/// The top and the inside round move together, so the section between where they were and where
/// they are is `d` high all along the sheet's inside length, `60 - t`: the volume added is
/// `50 (60 - t) d`. With the inside round off, the sharp corner is `(r, r - d)` from the outside
/// round's centre: past that round of radius `r + t` in the cases marked, which were refused
/// ("its offset's loops cross").
#[test]
fn a_bent_sheet_s_face_moves_in_past_where_its_sharp_corner_leaves_the_outside_round() {
    let mut past = 0;
    for (t, r) in [
        (1.0_f64, 1.0_f64),
        (2.5, 2.5),
        (3.0, 3.0),
        (2.0, 6.0),
        (4.0, 1.0),
    ] {
        for share in [-0.9, -0.8, -0.5, 0.4] {
            let d: f64 = share * t;
            past += usize::from(r.hypot(r - d) > r + t);
            let want = WIDTH * (60.0 - t) * d;
            let got = added(&sheet(t, r), t, r, d).unwrap_or_else(|e| panic!("{t} {r} {d}: {e}"));
            assert!((got - want).abs() < 1e-6, "{t} {r} {d}: {got} for {want}");
        }
    }
    assert!(past >= 8, "{past}");
}

/// Upright holes through the bend, cutting the line where the flat top meets the inside round,
/// standing on the inside round alone, or two of them. Each lies within the inside length, so
/// each upright line of it loses the same `d` as the sheet beside it: the volume added is
/// `(50 (60 - t) - n pi q^2) d`. The round cut so could not be taken off and put back ("its
/// contact line in pieces"), and every one of these moves was refused.
#[test]
fn a_bent_sheet_with_holes_through_its_bend_moves_as_if_drilled_after() {
    for (t, r, q, holes) in [
        (3.0, 3.0, 1.2, vec![[54.6, 20.0]]),
        (2.0, 6.0, 1.0, vec![[55.0, 25.0]]),
        (2.5, 5.0, 1.5, vec![[53.0, 12.0], [55.2, 31.0]]),
        (4.0, 1.0, 2.0, vec![[53.9, 30.0]]),
    ] {
        let mut body = sheet(t, r);
        for &[x, y] in &holes {
            let drill = make_cylinder([x, y, -5.0], q, 60.0).unwrap();
            body = boolean::boolean(body, drill, BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        for share in [-0.8, -0.3, 0.3] {
            let d: f64 = share * t;
            let count = f64::from(u32::try_from(holes.len()).unwrap());
            let want = (WIDTH * (60.0 - t) - count * std::f64::consts::PI * q * q) * d;
            let body = body.copy().unwrap();
            let got = added(&body, t, r, d).unwrap_or_else(|e| panic!("{t} {r} {d}: {e}"));
            assert!((got - want).abs() < 1e-5, "{t} {r} {d}: {got} for {want}");
        }
    }
}
