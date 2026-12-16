//! [`Body::enclosing_bounds`]: a box known without measuring the exact one holds it.

use super::*;
use crate::{BoolOp, boolean, box_solid, cylinder, decode_native_body, encode_native_body, sphere, torus, transform_matrix};

/// A turn about z that is no quarter turn (cosine 0.6, sine 0.8), then a move off the origin,
/// column-major.
const TURN: [[f64; 4]; 4] = [[0.6, 0.8, 0.0, 0.0], [-0.8, 0.6, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, -50.0, 30.0, 1.0]];

/// Bodies on each kind of face SMLib makes: planes, cylinders (one on a tilted axis), a sphere, a
/// torus, and a plate with a bore.
fn parts() -> Vec<(&'static str, Body)> {
    let block = box_solid(Vec3::new(-10.0, -5.0, 0.0), Vec3::new(10.0, 5.0, 4.0)).unwrap();
    let bore = cylinder(Vec3::new(2.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 2.0, 6.0).unwrap();
    let plate = boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap();
    vec![
        ("box", block),
        ("cylinder", cylinder(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.6, 0.8), 3.0, 7.0).unwrap()),
        ("sphere", sphere(Vec3::new(-4.0, 1.0, 2.0), 5.0).unwrap()),
        ("torus", torus(Vec3::new(3.0, -2.0, 1.0), 8.0, 2.0).unwrap()),
        ("plate with a bore", plate),
    ]
}

/// `b` read back from its record alone, as a part read from a file is: nothing measured yet.
fn read_back(b: &Body) -> Body {
    decode_native_body(&encode_native_body(b).unwrap()).unwrap()
}

fn holds(outer: &Aabb3, inner: &Aabb3) -> bool {
    outer.min.x <= inner.min.x
        && outer.min.y <= inner.min.y
        && outer.min.z <= inner.min.z
        && outer.max.x >= inner.max.x
        && outer.max.y >= inner.max.y
        && outer.max.z >= inner.max.z
}

/// The box `b` gives without measuring anything, checked against its exact box measured after:
/// it holds it, and is near enough to it to tell far parts apart.
fn check(name: &str, b: &Body) {
    let enclosing = b.enclosing_bounds().unwrap_or_else(|| panic!("{name}: a box is proved"));
    assert!(!b.has_cached_exact_bounds(), "{name}: nothing measured");
    let exact = b.exact_bounds().unwrap();
    assert!(holds(&enclosing, &exact), "{name}: {enclosing:?} holds {exact:?}");
    assert!(enclosing.diagonal() <= 1.5 * exact.diagonal() + 1.0, "{name}: {enclosing:?} is near {exact:?}");
    assert_eq!(b.enclosing_bounds(), Some(exact), "{name}: once measured, the exact box itself");
}

/// A body read from its record gives a box holding its exact box without building its kernel
/// form; so does a copy of it placed by a turn, from its part's record or, once measured, its
/// part's exact box, and with nothing moved.
#[test]
fn a_box_known_without_measuring_holds_the_exact_box() {
    for (name, part) in parts() {
        check(name, &read_back(&part));
        let placed = transform_matrix(&read_back(&part), TURN).unwrap();
        let lazy = || matches!(&placed.record, RecordCell::Moved(m) if m.made.get().is_none());
        assert!(lazy() || name != "box", "{name}: placed lazily");
        let was_lazy = lazy();
        assert!(placed.enclosing_bounds().is_some(), "{name} placed: a box is proved");
        assert_eq!(lazy(), was_lazy, "{name}: the placed record is not moved for its box");
        check(&format!("{name} placed"), &placed);
        let measured = read_back(&part);
        assert!(measured.exact_bounds().is_ok());
        let placed = transform_matrix(&measured, TURN).unwrap();
        let enclosing = placed.enclosing_bounds().unwrap();
        assert!(holds(&enclosing, &placed.exact_bounds().unwrap()), "{name}: placed from its part's measured box");
    }
}

#[test]
fn mesh_enclosing_bounds_caches_exact_bounds() {
    let m = crate::mesh_body(&[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 5.0, 2.0)], &[[0, 1, 2]]).unwrap();
    assert!(!m.has_cached_exact_bounds(), "fresh mesh starts unmeasured");
    let enc = m.enclosing_bounds().unwrap();
    assert!(m.has_cached_exact_bounds(), "mesh enclosing_bounds caches exact_bounds");
    assert_eq!(enc, m.exact_bounds().unwrap());
}

/// The box of a face's stored net ([`surface_hull`]).
fn net_hull(face: &brep::Face) -> Aabb3 {
    let mut h = Aabb3::EMPTY;
    surface_hull(face.nurbs.as_ref().expect("a net"), face.domain, &mut h).expect("a valid net");
    h
}

/// A procedural blend's surface lies within its definition's bound of its net, not on it: the box
/// takes the net's hull grown by that bound, and is refused where the bound is no number.
#[test]
fn a_procedural_blends_box_takes_in_its_bound() {
    use solidcore_record::brep::blend::BlendDefinition;

    // Two cylinders meeting at a tee: the round along their quartic edge is of no exact class.
    let post = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
    let arm = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 3.0, 15.0).unwrap();
    let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
    let rounded = crate::fillet(&tee, &[Vec3::new(4.0, 0.0, 13.0)], 1.0).unwrap();
    let mut record = rounded.record().clone();
    // As built: a box is proved, and it holds the exact one.
    let built = record_enclosure(&record).expect("a box is proved");
    assert!(holds(&built, &rounded.exact_bounds().unwrap()));
    let set = |record: &mut Brep, bound: f64| -> Option<Aabb3> {
        let mut hull = None;
        for face in &mut record.faces {
            if let Surface::Blend { definition } = &mut face.surface
                && let BlendDefinition::Procedural(r) = definition.as_mut()
            {
                r.bound = bound;
                hull = Some(net_hull(face));
            }
        }
        hull
    };
    // Far past the body, so that nothing else in the box covers it.
    let hull = set(&mut record, 50.0).expect("a procedural blend");
    let grown = record_enclosure(&record).expect("a box is proved");
    assert!(holds(&grown, &hull.inflated(50.0)), "{grown:?} holds {hull:?} grown by 50");
    set(&mut record, f64::NAN);
    assert_eq!(record_enclosure(&record), None, "no bound, no box");
}

/// So does a screw-swept wall's.
#[test]
fn a_screw_sweeps_box_takes_in_its_bound() {
    let bar = box_solid(Vec3::new(4.5, -8.0, -0.45), Vec3::new(12.0, 8.0, 0.45)).unwrap();
    let motion = solidcraft_kernel_api::sweep::SolidMotion::Screw { point: Vec3::ZERO, axis: Vec3::Z, angle: std::f64::consts::TAU, rise: 1.0 };
    let mut record = crate::swept_volume(&bar, &motion).unwrap().record().clone();
    let mut hull = None;
    for face in &mut record.faces {
        if let Surface::Sweep { definition } = &mut face.surface {
            definition.bound = 50.0;
            hull = Some(net_hull(face));
            break;
        }
    }
    let hull = hull.expect("a swept wall by its definition");
    let grown = record_enclosure(&record).expect("a box is proved");
    assert!(holds(&grown, &hull.inflated(50.0)), "{grown:?} holds {hull:?} grown by 50");
}
