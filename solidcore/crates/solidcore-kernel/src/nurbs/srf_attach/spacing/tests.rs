//! The places the cage takes along an edge: kept on an edge of constant speed, forward on any other,
//! at its vertices, the same either way along it and at every size.

use super::*;

/// A cubic along `x` from `0` to `k` in two pieces of the range `[0, 5]`, meeting at `joint`, with
/// inner control points at `inner` (parts of `k`).
fn edge(k: f64, joint: f64, inner: [f64; 5]) -> [Curve; 2] {
    let point = |x: f64| CPoint::from_point(Vec3::new(x * k, 0.0, 0.0));
    let [a, b, m, c, d] = inner;
    [
        ([0.0, a, b, m], [0.0, joint]),
        ([m, c, d, 1.0], [joint, 5.0]),
    ]
    .map(|(x, [u0, u1])| {
        Curve::new(
            x.map(point).to_vec(),
            3,
            vec![u0, u0, u0, u0, u1, u1, u1, u1],
        )
        .unwrap()
    })
}

const LINES: [f64; 4] = [1.0, 2.0, 3.0, 4.0];
const STATIONS: [f64; 8] = [0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 4.5, 5.0];

fn places(e: &[Curve; 2], stations: &[f64]) -> Vec<f64> {
    cage_places(&[&e[0], &e[1]], &LINES, 3, stations).unwrap()
}

#[test]
fn an_edge_of_constant_speed_keeps_its_places() {
    let even = edge(1.0, 2.0, [2.0 / 15.0, 4.0 / 15.0, 0.4, 0.6, 0.8]);
    for (got, want) in places(&even, &STATIONS).into_iter().zip(STATIONS) {
        assert!((got - want).abs() <= 1e-12, "{got}, not {want}");
    }
    // a cage of degree 1 is read at its stations, and a station off the edge is another edge's
    let e = edge(1.0, 2.0, [0.01, 0.39, 0.4, 0.41, 0.9]);
    let ends = [-1.0, 0.0, 5.0, 6.0];
    assert_eq!(places(&e, &ends), ends);
    let got = cage_places(&[&e[0], &e[1]], &LINES, 1, &LINES).unwrap();
    assert!(got.iter().zip(LINES).all(|(a, b)| (a - b).abs() <= 1e-12));
}

/// Short handles at the joint and at an end, where the edge stands almost still: the places run
/// forward and lie where the edge's length is Schoenberg's approximation of it, read here off the
/// edge itself, whose length is its `x`. The edge the other way round, and a part of any size, have
/// the same places.
#[test]
fn the_places_smooth_an_uneven_edge() {
    let inner = [0.002, 0.395, 0.4, 0.401, 0.7];
    let e = edge(1.0, 2.0, inner);
    let x = |u: f64| {
        let c = if u <= 2.0 { &e[0] } else { &e[1] };
        c.eval_pt(u, if u == 5.0 { Side::Right } else { Side::Left })
            .unwrap()
            .x
    };
    let got = places(&e, &STATIONS);
    assert_eq!((got[0], got[7]), (0.0, 5.0));
    assert!(got.windows(2).all(|w| w[0] < w[1]), "{got:?}");
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0, 5.0, 5.0];
    let at = [0.0, 1.0 / 3.0, 1.0, 2.0, 3.0, 4.0, 14.0 / 3.0, 5.0];
    let points = at.map(|u| CPoint::from_point(Vec3::new(x(u), 0.0, 0.0)));
    let smoothed = Curve::new(points.to_vec(), 3, knots).unwrap();
    for (&u, &p) in STATIONS.iter().zip(&got).take(7) {
        let want = smoothed.eval_pt(u, Side::Left).unwrap().x;
        assert!((x(p) - want).abs() <= 1e-12, "{u}: {} not {want}", x(p));
    }
    let [a, b, m, c, d] = inner;
    let back = edge(1.0, 3.0, [1.0 - d, 1.0 - c, 1.0 - m, 1.0 - b, 1.0 - a]);
    for (p, q) in got.iter().zip(places(&back, &STATIONS).iter().rev()) {
        assert!(
            (x(*p) - x(5.0 - q)).abs() <= 1e-12,
            "{p} and {q} the other way"
        );
    }
    for k in [1e-2, 1e3] {
        for (p, q) in got.iter().zip(places(&edge(k, 2.0, inner), &STATIONS)) {
            assert!(
                (x(*p) - x(q)).abs() <= 1e-12,
                "{p}, {q} at {k} times the size"
            );
        }
    }
    // an edge that stands still at its joint is measured too
    let still = edge(1.0, 2.0, [0.1, 0.4, 0.4, 0.4, 0.7]);
    let got = places(&still, &STATIONS);
    assert!(got.windows(2).all(|w| w[0] < w[1]), "{got:?}");
    // a line of the cage a rounding past the joint
    let lines = [1.0, 2.0f64.next_up(), 3.0, 4.0];
    let got = cage_places(&[&e[0], &e[1]], &lines, 1, &lines).unwrap();
    assert!(got.iter().zip(lines).all(|(a, b)| (a - b).abs() <= 1e-12));
}

/// The edge `x = u³` stands still at its start, where every place up to a thousandth has its length to
/// `1e-9` of the whole: a length is still found at its cube root, to the last step's [`CLOSE`] and what it
/// leaves, and the places run forward. The same from the other end, as far as `1 - x` holds the length.
#[test]
fn a_length_is_found_where_the_edge_stands_still() {
    for k in [1e-2, 1.0, 1e3] {
        let edge = |x: [f64; 4]| {
            let points = x.map(|x| CPoint::from_point(Vec3::new(x * k, 0.0, 0.0)));
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
            Curve::new(points.to_vec(), 3, knots).unwrap()
        };
        let (from, to) = (edge([0.0, 0.0, 0.0, 1.0]), edge([0.0, 1.0, 1.0, 1.0]));
        let (from, to) = (Lengths::new(&[&from], &[]), Lengths::new(&[&to], &[]));
        let (from, to) = (from.unwrap(), to.unwrap());
        let mut last = [0.0, 1.0];
        for place in [1e-8, 1e-6, 1e-4, 1e-3, 0.1, 0.5, 0.9] {
            let got = from.at(place * place * place * k).unwrap();
            assert!((got - place).abs() <= 4.0 * CLOSE, "{got}, not {place}");
            assert!(got > last[0], "{got} after {}", last[0]);
            last[0] = got;
            if place >= 1e-3 {
                let got = to.at((1.0 - place * place * place) * k).unwrap();
                let want = 1.0 - place;
                assert!((got - want).abs() <= 4.0 * CLOSE, "{got}, not {want}");
                assert!(got < last[1], "{got} before {}", last[1]);
                last[1] = got;
            }
        }
    }
}

#[test]
fn an_edge_that_cannot_be_measured_is_refused() {
    let still = edge(0.0, 2.0, [0.0; 5]);
    assert!(cage_places(&[&still[0], &still[1]], &LINES, 3, &STATIONS).is_err());
    assert!(cage_places(&[], &LINES, 3, &STATIONS).is_err());
    let e = edge(1.0, 2.0, [0.1, 0.3, 0.4, 0.6, 0.8]);
    assert!(cage_places(&[&e[0], &e[1]], &LINES, 0, &STATIONS).is_err());
}
