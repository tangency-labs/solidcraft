//! One routine builds a panel of any shape: a plate, a tube, a ball, a ring and a free-form panel, each
//! against a volume worked out by hand.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

use cad_values::Vec3;
use solidcraft_feature_sheet_masters::{Joint, Masters};
use solidcraft_feature_sheet_solid::{Piece, SolidRefused, solid};
use solidcraft_kernel::query::Query;
use solidcraft_kernel::{Body, BoolOp};

const T: f64 = 2.0;
const O: Vec3 = Vec3::new(0.0, 0.0, 0.0);

/// `body` as masters: its panels named by their place, and `joint` on every edge two of them share.
fn masters(body: Body, joint: Joint) -> Masters {
    let names = (0..body.face_count()).map(|f| format!("P{f}")).collect();
    let joints: BTreeMap<usize, Joint> = {
        let q = Query::of(&body);
        (0..body.edge_count()).filter(|e| q.edge_faces(*e).into_iter().collect::<BTreeSet<_>>().len() == 2).map(|e| (e, joint)).collect()
    };
    Masters::new(body, T, names, &joints).unwrap()
}

/// `body` without the faces `gone` picks by their middle.
fn open(body: &Body, gone: impl Fn(Vec3) -> bool) -> Body {
    let faces: Vec<usize> = body.faces(1e-3).unwrap().iter().filter(|f| gone(f.centroid)).map(|f| f.index).collect();
    solidcraft_kernel::remove_faces(body, &faces).unwrap()
}

/// The one piece of `made`, checked against the volume `want`.
fn whole(made: &[Piece], want: f64, what: &str) {
    let [piece] = made else { panic!("{what}: {} pieces", made.len()) };
    assert!(!piece.solid.is_surface(), "{what} is a solid");
    let got = solidcraft_kernel::measure_mass(&piece.solid).unwrap().volume;
    assert!((got - want).abs() <= want * 1e-6, "{what}: {got} mm³, not {want}");
}

/// Each surface faces away from the solid it is the skin of, so the metal goes on outside.
#[test]
fn a_plate_a_tube_a_ball_and_a_ring_go_through_the_same_lines() {
    // The top of a box 60 x 40: 2400 mm² by 2 mm.
    let plate = open(&solidcraft_kernel::box_solid(O, Vec3::new(60.0, 40.0, 20.0)).unwrap(), |c| c.z < 19.0);
    whole(&solid(&masters(plate, Joint::Seam)).unwrap(), 2400.0 * T, "a plate");
    // A closed tube, 28 mm inside and 30 mm outside, 100 mm long. It is whole: nothing slits it.
    let tube = open(&solidcraft_kernel::cylinder(O, Vec3::new(0.0, 0.0, 1.0), 28.0, 100.0).unwrap(), |c| !(1.0..99.0).contains(&c.z));
    whole(&solid(&masters(tube, Joint::Seam)).unwrap(), PI * (30.0f64.powi(2) - 28.0f64.powi(2)) * 100.0, "a closed tube");
    // A ball's shell from 58 mm to 60 mm, which has no flat at all.
    let ball = solidcraft_kernel::sphere(O, 58.0).unwrap().as_closed_surface().unwrap();
    whole(&solid(&masters(ball, Joint::Seam)).unwrap(), 4.0 / 3.0 * PI * (60.0f64.powi(3) - 58.0f64.powi(3)), "a closed ball");
    // A ring 40 mm to its middle, its section's radius 10 mm inside and 12 mm outside: the section's area
    // by the way its middle goes round, 2π 40.
    let ring = solidcraft_kernel::torus(O, 40.0, 10.0).unwrap().as_closed_surface().unwrap();
    whole(&solid(&masters(ring, Joint::Seam)).unwrap(), PI * (12.0f64.powi(2) - 10.0f64.powi(2)) * 2.0 * PI * 40.0, "a closed ring");
}

/// What this builder doesn't make yet it refuses, naming the two panels.
#[test]
fn a_rip_and_a_bend_are_refused_by_name_until_their_steps() {
    let ball = |x: f64| solidcraft_kernel::sphere(Vec3::new(x, 0.0, 0.0), 60.0).unwrap();
    let skin = solidcraft_kernel::boolean(&ball(0.0), &ball(70.0), BoolOp::Union).unwrap().unwrap().as_closed_surface().unwrap();
    let pair = ("P0".to_owned(), "P1".to_owned());
    assert_eq!(solid(&masters(skin.clone(), Joint::Rip { gap: 1.0 })).unwrap_err(), SolidRefused::Rip(pair.0.clone(), pair.1.clone()));
    assert_eq!(solid(&masters(skin, Joint::Bend { radius: 3.0 })).unwrap_err(), SolidRefused::Bend(pair.0, pair.1));
}
