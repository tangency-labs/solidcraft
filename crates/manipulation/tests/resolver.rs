#![cfg(feature = "solidcore")]

use solidcraft_manipulation::ResolveError::{InvalidOperation, InvalidSnap, NonFinite, Unavailable};
use solidcraft_manipulation::{Resolver, Sample, Snap, Triple};
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::manipulation::{Authority, Binding, Candidate, Datum, Frame, ManipulationSet, Motion, Operation, TurnDomain};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn id(name: &str) -> NodeId {
    NodeId::new(name).unwrap()
}

const X: Triple = [1.0, 0.0, 0.0];
const Y: Triple = [0.0, 1.0, 0.0];
const Z: Triple = [0.0, 0.0, 1.0];

fn description(motion: Motion) -> ManipulationSet {
    let datum = Datum { reference: id("base"), frame: Frame::World, origin_mm: [0.0; 3] };
    let operation = Operation { id: id("edit"), datum, motion };
    ManipulationSet::new(vec![Binding::length(id("a")), Binding::length(id("b")), Binding::angle(id("angle"))], vec![operation])
}

fn ray(x: f64, y: f64) -> Sample {
    Sample::Ray { origin: [x, y, 10.0], direction: [0.0, 0.0, -2.0] }
}

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
}

#[test]
fn span_keeps_its_grab_offset_and_direction_across_zero() {
    let mut set = description(Motion::Span { length: id("a"), direction: [-3.0, 0.0, 0.0] });
    set.operations[0].datum.origin_mm = [10.0, 0.0, 0.0];
    set.bindings[0].min = Some(-4.0);
    // Initial tip x=8, press at x=7. Moving right by 3 changes +2 to -1.
    let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Span(2.0), ray(7.0, 1.0)).unwrap();
    assert_eq!(resolver.resolve(ray(10.0, 1.0), Snap::Free), Ok(Candidate::Span(-1.0)));
    assert_eq!(resolver.resolve(Sample::Point([10.0, 9.0, 2.0]), Snap::Free), Ok(Candidate::Span(-1.0)));
    assert_eq!(resolver.resolve(ray(20.0, 1.0), Snap::Free), Ok(Candidate::Span(-4.0)));
    assert_eq!(resolver.resolve(ray(7.0, 1.0), Snap::Free), Ok(Candidate::Span(2.0)));
}

#[test]
fn snap_rounds_travel_or_chooses_one_absolute_target_without_feeding_back() {
    let set = description(Motion::Span { length: id("a"), direction: X });
    let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Span(0.25), ray(0.0, 0.0)).unwrap();
    let sample = ray(-1.75, 0.0);
    assert_eq!(resolver.resolve(sample, Snap::Step(1.0)), Ok(Candidate::Span(-1.75)));
    let targets = Snap::Targets { values: &[-1.0, -2.0], tolerance: 0.5 };
    assert_eq!(resolver.resolve(sample, targets), Ok(Candidate::Span(-1.0)));
    assert_eq!(resolver.resolve(sample, Snap::Free), Ok(Candidate::Span(-1.5)));
    for step in [0.0, f64::NAN, f64::INFINITY, -1.0, 1e-30] {
        assert_eq!(resolver.resolve(sample, Snap::Step(step)), Err(InvalidSnap));
    }
}

#[test]
fn oblique_offsets_are_independent_and_use_the_captured_view_plane() {
    let mut set = description(Motion::Translate { offsets: [id("a"), id("b")], directions: [X, [3.0, 4.0, 0.0]] });
    set.operations[0].datum.frame = Frame::View;
    set.operations[0].datum.origin_mm = [0.0, 0.0, 3.0];
    let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Translate([1.0, -1.0]), ray(0.0, 0.0)).unwrap();
    set.operations[0].datum.origin_mm = [0.0; 3];
    assert_eq!(resolver.datum().origin_mm[2], 3.0);
    // At z=3 the ray reaches (5,4,3). Travel is 2*X + 5*(3/5,4/5,0).
    let projected = Sample::Ray { origin: [8.0, 4.0, 6.0], direction: [-1.0, 0.0, -1.0] };
    for sample in [projected, Sample::Point([5.0, 4.0, 21.0])] {
        let Candidate::Translate([a, b]) = resolver.resolve(sample, Snap::Free).unwrap() else { panic!() };
        close(a, 3.0);
        close(b, 4.0);
        assert_eq!(resolver.resolve(sample, Snap::Step(1.0)), Ok(Candidate::Translate([3.0, 4.0])));
    }
}

#[test]
fn singular_or_invalid_input_never_switches_constraint() {
    let mut set = description(Motion::Translate { offsets: [id("a"), id("b")], directions: [X, X] });
    let initial = Candidate::Translate([0.0; 2]);
    assert!(matches!(Resolver::begin(&set, &id("edit"), initial, ray(0.0, 0.0)), Err(Unavailable)));
    set.operations[0].motion = Motion::Translate { offsets: [id("a"), id("b")], directions: [X, Y] };
    let mut resolver = Resolver::begin(&set, &id("edit"), initial, ray(0.0, 0.0)).unwrap();
    for direction in [X, Z, [0.0; 3]] {
        let sample = Sample::Ray { origin: Z, direction };
        assert_eq!(resolver.resolve(sample, Snap::Free), Err(Unavailable));
    }
    assert_eq!(resolver.resolve(Sample::Point([f64::NAN; 3]), Snap::Free), Err(NonFinite));
    set.operations[0].motion = Motion::Span { length: id("a"), direction: Z };
    assert!(matches!(Resolver::begin(&set, &id("edit"), Candidate::Span(0.0), ray(1.0, 1.0)), Err(Unavailable)));
    set.bindings[0].authority = Authority::Result;
    assert!(matches!(Resolver::begin(&set, &id("edit"), Candidate::Span(0.0), Sample::Point(X)), Err(InvalidOperation)));
}

fn turn(domain: TurnDomain, initial: f64, grab: Sample) -> Resolver {
    let set = description(Motion::Turn { angle: id("angle"), axis: Z, domain });
    Resolver::begin(&set, &id("edit"), Candidate::Turn(initial), grab).unwrap()
}

#[test]
fn turns_distinguish_sweep_orientation_and_accumulated_travel() {
    for (domain, expected) in [(TurnDomain::Orientation, 0.0), (TurnDomain::Sweep, TAU), (TurnDomain::Accumulated, TAU)] {
        let mut resolver = turn(domain, 3.0 * FRAC_PI_2, Sample::Point(X));
        assert_eq!(resolver.resolve(Sample::Point(Z), Snap::Free), Err(Unavailable));
        assert_eq!(resolver.resolve(ray(0.0, -1.0), Snap::Step(0.0)), Err(InvalidSnap));
        let Candidate::Turn(value) = resolver.resolve(ray(0.0, 1.0), Snap::Free).unwrap() else { panic!() };
        close(value, expected);
    }
    let mut resolver = turn(TurnDomain::Accumulated, 0.0, Sample::Point([1.0, -1.0, 1.0]));
    let Candidate::Turn(value) = resolver.resolve(Sample::Point([1.0, 1.0, -1.0]), Snap::Free).unwrap() else { panic!() };
    close(value, FRAC_PI_2);
}

#[test]
fn two_turns_survive_different_sample_rates_in_either_direction() {
    for sign in [1.0, -1.0] {
        for count in [8, 24, 97] {
            let mut resolver = turn(TurnDomain::Accumulated, 0.0, Sample::Point(X));
            for i in 1..=count {
                let angle = sign * 4.0 * PI * f64::from(i) / f64::from(count);
                let (sin, cos) = cad_geom::det::sin_cos(angle);
                let sample = Sample::Point([cos, sin, 0.0]);
                let Candidate::Turn(value) = resolver.resolve(sample, Snap::Free).unwrap() else { panic!() };
                close(value, angle);
            }
        }
    }
}

#[test]
fn orientation_respects_upper_only_and_symmetric_bounds_at_rest() {
    for min in [None, Some(-PI)] {
        let mut set = description(Motion::Turn { angle: id("angle"), axis: Z, domain: TurnDomain::Orientation });
        set.bindings[2].min = min;
        set.bindings[2].max = Some(PI);
        let start = Candidate::Turn(-FRAC_PI_2);
        let mut resolver = Resolver::begin(&set, &id("edit"), start, Sample::Point(X)).unwrap();
        assert_eq!(resolver.resolve(Sample::Point(X), Snap::Free), Ok(start));
        assert_eq!(resolver.resolve(Sample::Point(X), Snap::Step(0.1)), Ok(start));
    }
}

#[test]
fn orientation_projects_the_excluded_arc_to_the_nearest_endpoint() {
    let mut set = description(Motion::Turn { angle: id("angle"), axis: Z, domain: TurnDomain::Orientation });
    set.bindings[2].min = Some(-FRAC_PI_2);
    set.bindings[2].max = Some(FRAC_PI_2);
    for sign in [-1.0, 1.0] {
        let start = sign * FRAC_PI_2;
        let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Turn(start), Sample::Point(X)).unwrap();
        let (sin, cos) = cad_geom::det::sin_cos(sign * 0.1);
        // Outward travel is 0.1 from this endpoint and PI - 0.1 from the other.
        for snap in [Snap::Free, Snap::Step(0.1), Snap::Targets { values: &[0.0], tolerance: 0.01 }] {
            assert_eq!(resolver.resolve(ray(cos, sin), snap), Ok(Candidate::Turn(start)));
        }
        // Crossing the excluded arc's midpoint makes the other end closer.
        let (far_sin, far_cos) = cad_geom::det::sin_cos(sign * 2.0);
        assert_eq!(resolver.resolve(ray(far_cos, far_sin), Snap::Free), Ok(Candidate::Turn(-start)));
        // Back inside the legal arc the unmodified value is available again.
        let Candidate::Turn(value) = resolver.resolve(ray(cos, -sin), Snap::Free).unwrap() else { panic!() };
        close(value, start - sign * 0.1);
    }
}
