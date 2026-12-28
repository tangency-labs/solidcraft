use std::cell::Cell;

use solidcore::nurbs::math::NOW;

use super::*;

thread_local! {
    /// The nets this thread made by inserting or removing a named knot ([`inserted`], [`removed`]).
    pub(super) static NETS_MADE: Cell<usize> = const { Cell::new(0) };
}

/// The nets `run` makes, with what it gives.
fn nets_made<T>(run: impl FnOnce() -> T) -> (usize, T) {
    NETS_MADE.set(0);
    let out = run();
    (NETS_MADE.get(), out)
}

/// A patch over 30 by 20, one cubic span in u by one straight span in v, on (0, 1) both ways.
fn patch() -> NurbSurface {
    let net = [[0.0, 1.0], [2.0, 0.0], [-1.0, 2.0], [0.0, 1.0]];
    let row = |(x, z): (f64, [f64; 2])| {
        vec![
            CPoint::new(x, 0.0, z[0], NOW),
            CPoint::new(x, 20.0, z[1], NOW),
        ]
    };
    NurbSurface::new(
        [0.0, 10.0, 20.0, 30.0]
            .into_iter()
            .zip(net)
            .map(row)
            .collect(),
        3,
        1,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap()
}

/// `s` as a one-face sheet.
fn sheet_on(s: &NurbSurface) -> Brep {
    let s = BSplineSurface::from_gw_nurb(s);
    record(run(CALL, |k| sheet_starting(k, s, None)).unwrap()).unwrap()
}

/// The knots that cut (0, 1) into `spans[0]` equal spans in u and `spans[1]` in v, u first.
fn cut_into(spans: [u32; 2]) -> Vec<KnotTimes> {
    let way = |direction, n: u32| {
        (1..n).map(move |i| KnotTimes {
            direction,
            value: f64::from(i) / f64::from(n),
            times: 1,
        })
    };
    let [u, v] = spans;
    way(Direction::U, u).chain(way(Direction::V, v)).collect()
}

fn edited(sheet: &Brep, make: Make) -> Result<(Brep, EditReport), EditRefusal> {
    let limits = EditLimits {
        tolerance: 1e-6,
        keep: None,
    };
    edit_faces_with(sheet, &[FaceMake { face: 0, make }], &limits)
}

/// A cubic by straight face is cut into patches of 4 · 2 points, one for each pair of spans. So
/// 512 by 256 spans are 1 048 576 points, the most there may be, and are made: a net of 512 + 3 by
/// 256 + 1. With one span more in u it is 513 · 256 · 8 = 1 050 624, refused before any net is made.
#[test]
fn a_knot_insertion_past_its_budget_is_refused_before_a_net_is_made() {
    let sheet = sheet_on(&patch());
    let (made, over) = nets_made(|| edited(&sheet, Make::InsertKnots(cut_into([513, 256]))));
    assert_eq!(
        over.unwrap_err(),
        EditRefusal::TooManySamples {
            samples: 1_050_624,
            max: 1_048_576,
        }
    );
    assert_eq!(made, 0, "nets made for a refused insertion");

    let (made, at) = nets_made(|| edited(&sheet, Make::InsertKnots(cut_into([512, 256]))));
    let (_, report) = at.unwrap();
    assert_eq!(report.faces[0].after.count, [515, 257]);
    assert_eq!(made, 511 + 255);
}

/// The same for named knots to remove. The bound cuts the face at its knots before the removal too,
/// so a face of 513 by 256 spans is past the budget whichever knot goes.
#[test]
fn a_knot_removal_past_its_budget_is_refused_before_a_net_is_made() {
    let fine = cut_into([513, 256]);
    let sheet = sheet_on(&inserted(&patch(), &fine).unwrap());
    let one = Make::RemoveKnots(Some(vec![fine[0]]));
    let (made, over) = nets_made(|| edited(&sheet, one));
    assert_eq!(
        over.unwrap_err(),
        EditRefusal::TooManySamples {
            samples: 1_050_624,
            max: 1_048_576,
        }
    );
    assert_eq!(made, 0, "nets made for a refused removal");
}

/// The knots worked out from a request are those of the surface the kernel makes for it: knots out
/// of order, one asked for twice in two goes, and one that is there already.
#[test]
fn the_knots_worked_out_are_the_ones_made() {
    let knot = |direction, value, times| KnotTimes {
        direction,
        value,
        times,
    };
    let of = |s: &NurbSurface| [s.u_knots().to_vec(), s.v_knots().to_vec()];
    let s = patch();
    let put_in = [
        knot(Direction::U, 0.7, 2),
        knot(Direction::V, 0.3, 1),
        knot(Direction::U, 0.2, 1),
        knot(Direction::U, 0.7, 1),
        knot(Direction::V, 0.1, 1),
    ];
    let more = inserted(&s, &put_in).unwrap();
    assert_eq!(knots_inserted(0, &s, &put_in).unwrap(), of(&more));
    assert_eq!(
        of(&more),
        [
            vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.7, 0.7, 0.7, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.1, 0.3, 1.0, 1.0],
        ]
    );
    let take_out = [
        knot(Direction::U, 0.7, 1),
        knot(Direction::V, 0.3, 1),
        knot(Direction::U, 0.7, 1),
    ];
    let fewer = removed(&more, &take_out).unwrap();
    assert_eq!(knots_removed(0, &more, &take_out).unwrap(), of(&fewer));
    assert_eq!(
        of(&fewer),
        [
            vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.7, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.1, 1.0, 1.0],
        ]
    );
}
