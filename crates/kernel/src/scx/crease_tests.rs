//! Which creases a Boolean looks at for a place where they turn over ([`super::split_crease_turns`]).

use super::{CREASES, ScxBody, scx_of, with_cx};
use crate::tests::{edge_points, mitred_tubes};
use crate::{Body, BoolOp, boolean, box_solid, cylinder, sphere, transform};
use solidcraft_geom::prelude::*;
use solidcraft_values::Vec3;

fn joined(a: &Body, b: &Body) -> Body {
    boolean(a, b, BoolOp::Union).unwrap().unwrap()
}

/// How many creases `f` looked at, and what it made.
fn counted<T>(f: impl FnOnce() -> T) -> (usize, T) {
    let before = CREASES.with(std::cell::Cell::get);
    let made = f();
    (CREASES.with(std::cell::Cell::get) - before, made)
}

/// Whether `b` has a vertex at both points where the tubes of the elbow are tangent.
fn cut_at_the_tips(b: &Body) -> bool {
    let at: Vec<Vec3> = scx_of(b.held_body().unwrap()).unwrap().vertices().map(|v| v.point()).map(|p| Vec3::new(p.x, p.y, p.z)).collect();
    [40.0, -40.0].into_iter().all(|y| at.iter().any(|v| v.dist(Vec3::new(0.0, y, 80.0)) < 1e-6))
}

/// Balls let into a post one after another: each join looks at its own ball's crease only, not at
/// those of the balls before it.
#[test]
fn joining_one_body_after_another_looks_at_each_crease_once() {
    let mut post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 80.0).unwrap();
    let mut looked = Vec::new();
    for k in 0..6 {
        let ball = sphere(Vec3::new(10.0, 0.0, 10.0 + 12.0 * f64::from(k)), 3.0).unwrap();
        let (n, made) = counted(|| joined(&post, &ball));
        looked.push(n);
        post = made;
    }
    assert!(looked[0] > 0);
    assert_eq!(looked, [looked[0]; 6]);
    assert!(post.validity().is_empty(), "{:?}", post.validity());
}

/// The mitred elbow with its crease whole, as no Boolean of ours leaves it: it turns over at both
/// points where the tubes are tangent. `read` says of it that its creases were looked at.
fn elbow_left_whole(read: bool) -> Body {
    let [low, high] =
        mitred_tubes(&cylinder(Vec3::ZERO, Vec3::Z, 40.0, 120.0).unwrap(), &cylinder(Vec3::new(80.0, 0.0, 80.0), -Vec3::X, 40.0, 120.0).unwrap());
    let whole = with_cx(|cx| {
        let [a, b] = [&low, &high].map(|t| scx_of(t.held_body().unwrap()).unwrap());
        scx_boolean::boolean(a, b, scx_boolean::BooleanOp::Union, cx).unwrap().body
    });
    let elbow = Body::of_scx(ScxBody { creases_read: read, ..ScxBody::hold(whole) });
    assert!(!cut_at_the_tips(&elbow));
    elbow
}

/// A round peg standing out of the upright tube, far from the mitre, along x or against it.
fn far_peg(side: f64) -> Body {
    cylinder(Vec3::new(30.0 * side, 0.0, 20.0), Vec3::X * side, 5.0, 30.0).unwrap()
}

/// The crease of an elbow nobody looked at is cut where it turns over by a join far from it. The
/// next join does not look at it again, and it stays cut.
#[test]
fn a_crease_nobody_looked_at_is_cut_by_the_next_join_and_then_left() {
    let elbow = elbow_left_whole(false);
    let (first, one) = counted(|| joined(&elbow, &far_peg(1.0)));
    assert!(cut_at_the_tips(&one));
    let (second, two) = counted(|| joined(&one, &far_peg(-1.0)));
    assert!(cut_at_the_tips(&two));
    // The pegs' own creases are left out: two cylinders tangent nowhere.
    assert!(first > 0);
    assert_eq!(second, 0);
    assert!(two.validity().is_empty(), "{:?}", two.validity());
}

/// An elbow said wrongly to have been looked at, so that a crease passed over shows as one left
/// whole. A join far from the mitre passes over it; every join that changes the crease, gives it
/// a new number or finds the body moved looks at it and cuts it.
#[test]
fn a_crease_a_join_changes_is_looked_at_again() {
    let elbow = elbow_left_whole(true);
    assert!(!cut_at_the_tips(&joined(&elbow, &far_peg(1.0))), "the crease was looked at: this test shows nothing");

    // a small block on each edge of the mitre, as far from the tips as it goes, takes a piece out
    // of the crease
    let tips = [40.0, -40.0].map(|y| Vec3::new(0.0, y, 80.0));
    let off = |p: &Vec3| tips.iter().map(|t| p.dist(*t)).fold(f64::INFINITY, f64::min);
    let on_mitre: Vec<Vec3> = (0..elbow.edge_count())
        .map(|e| edge_points(&elbow, e))
        .filter(|points| points.iter().all(|p| (p.x + p.z - 80.0).abs() < 1e-6))
        .filter_map(|points| points.into_iter().max_by(|a, b| off(a).total_cmp(&off(b))))
        .collect();
    assert_eq!(on_mitre.len(), 2);
    let mut split = elbow.clone();
    for p in on_mitre {
        assert!(off(&p) > 10.0, "{p:?}");
        let half = Vec3::new(3.0, 3.0, 3.0);
        split = joined(&split, &box_solid(p - half, p + half).unwrap());
    }
    assert!(cut_at_the_tips(&split), "the crease was split");

    // the elbow joined to a peg: its edges come in as the second body's
    let renumbered = joined(&joined(&far_peg(1.0), &far_peg(1.0)), &elbow);
    assert!(cut_at_the_tips(&renumbered), "the crease came from the second body");

    let up = Vec3::new(0.0, 0.0, 10.0);
    let moved = transform(&transform(&elbow, up, Vec3::ZERO, Vec3::Z, 0.0).unwrap(), -up, Vec3::ZERO, Vec3::Z, 0.0).unwrap();
    assert!(cut_at_the_tips(&joined(&moved, &far_peg(1.0))), "the body was moved");
}
