//! Rounds of contact order above 2, which no application offers, against the area their sections
//! take off.
#![allow(clippy::unwrap_used)] // tests

use std::f64::consts::PI;

use solidcore_ops::blend::fillet_smooth_ordered;
use solidcore_ops::{make_box, Body, CheckLevel, Error, Order};

/// The box from the origin to (10, 10, 4), and its edge at x = 10, z = 4.
fn block() -> (Body, Order, usize) {
    let body = make_box([0.0; 3], [10.0, 10.0, 4.0]).unwrap();
    let order = body.own_order();
    let near = |e: usize| {
        body.edge_closest_point(&order, e, [10.0, 5.0, 4.0])
            .unwrap()
            .is_some_and(|c| c.distance < 1e-9)
    };
    let edge = (0..order.edges.len()).find(|&e| near(e)).unwrap();
    (body, order, edge)
}

#[test]
fn a_round_of_each_order_takes_off_the_circles_area() {
    // A ball of radius 1 in the square corner takes off 1 - pi/4 along the edge's 10 mm.
    let want = 400.0 - 10.0 * (1.0 - PI / 4.0);
    for contact in [2, 3, 4] {
        let (body, order, edge) = block();
        fillet_smooth_ordered(&body, &order, &[edge], 1.0, contact, None).unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "order {contact}: {}", report.text);
        assert_eq!(body.own_order().faces.len(), 7, "order {contact}");
        let got = body.volume(1e-9).unwrap();
        // 1e-6 mm over the round, under 16 mm2.
        assert!(
            (got - want).abs() <= 1.6e-5,
            "order {contact}: {got}, want {want}"
        );

        let (sharper, order, edge) = block();
        fillet_smooth_ordered(&sharper, &order, &[edge], 1.0, contact, Some(0.5)).unwrap();
        let other = sharper.volume(1e-9).unwrap();
        assert!(
            other < 400.0 && (other - want).abs() > 1e-3,
            "order {contact}: another fullness takes off another area: {other}"
        );
    }
}

#[test]
fn a_round_that_is_none_is_refused_and_leaves_the_body() {
    let (body, order, edge) = block();
    let past = order.edges.len();
    for (edges, radius, contact, fullness) in [
        (vec![], 1.0, 3, None),
        (vec![past], 1.0, 3, None),
        (vec![edge, edge], 1.0, 3, None),
        (vec![edge], 0.0, 3, None),
        (vec![edge], f64::NAN, 3, None),
        (vec![edge], 1.0, 1, None),
        (vec![edge], 1.0, 5, None),
        (vec![edge], 1.0, 3, Some(1.0)),
        (vec![edge], 1.0, 3, Some(f64::NAN)),
    ] {
        let refused = fillet_smooth_ordered(&body, &order, &edges, radius, contact, fullness);
        assert!(
            matches!(refused, Err(Error::Argument)),
            "{edges:?} {radius} {contact} {fullness:?}: {refused:?}"
        );
    }
    assert!((body.volume(1e-9).unwrap() - 400.0).abs() <= 1e-6);
}
