//! A body a boolean proved to be a solid, unchanged since, is not proved again as the next
//! boolean's operand (#14830), counted by the kernel's volume-sign decisions (feature
//! `profile`: `mass::enclosure::volume_sign`, one call per decision).
//!
//! A proved cut ([`Contract::Proved`]) decides a volume's sign only where it proves a body (the
//! validity check, then one `volume_sign`): once for each operand that brings neither a proof
//! that stands nor a template, and once for its solid result. The boolean itself decides none:
//! it is the one the default contract runs, which decides none at all
//! (`a_boolean_under_the_default_contract_proves_nothing`).
//! A primitive operand (the plate, each drill) takes its facing from the template it was built
//! from (`is_outward_primitive`: a certificate from the template's closed form, no volume).
//! It certifies here: its bound is the template's volume (20000 for the plate, 48 pi for a
//! drill) less terms of rounding size, the box's faces being planes through its own corners and
//! the cylinder's only off by its rational circle's rounding. An operand a proved cut made
//! brings that cut's proof.
//!
//! brep-bench's boolean/drilled-plate: a plate cut by nine drills, one after another. Each of
//! the 9 cuts decides its result's sign: 9 decisions. The first operand of cuts 2 to 9 is the
//! cut before's result, which holds that cut's proof; edited in between (which drops the proof),
//! each of those 8 is decided again: 9 + 8 = 17. The 8 between the two are the proofs taken.
#![cfg(feature = "profile")]
#![allow(clippy::unwrap_used)]

use solidcore_ops::bead::{beads, Joint};
use solidcore_ops::boolean::boolean_with;
use solidcore_ops::session::{self, CallProfile};
use solidcore_ops::{make_box, make_cylinder, Body, BooleanOp, Contract};

/// The volume-sign decisions in `calls`.
fn decisions(calls: &[CallProfile]) -> u64 {
    calls
        .iter()
        .flat_map(|c| &c.profile.summary)
        .filter(|s| s.name == "mass::enclosure::volume_sign")
        .map(|s| s.count)
        .sum()
}

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

fn plate() -> Body {
    make_box([0.0, 0.0, 0.0], [100.0, 20.0, 10.0]).unwrap()
}

/// Drill `i` (1 to 9): radius 2 at (10 i, 10), running past both faces.
fn drill(i: u32) -> Body {
    make_cylinder([10.0 * f64::from(i), 10.0, -1.0], 2.0, 12.0).unwrap()
}

/// `a` less `b`, proved ([`Contract::Proved`]: the contract that makes and takes proofs).
fn cut(a: Body, b: Body) -> Body {
    boolean_with(a, b, BooleanOp::Subtract, Contract::Proved)
        .unwrap()
        .unwrap()
}

/// `b` after an edit that changes nothing (the identity transform): any edit, through the
/// body's lock, drops the proof.
fn unproved(b: Body) -> Body {
    b.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    b
}

/// The drilled plate, each cut's result kept as it is (`fresh`: false) or edited by the
/// identity, which drops its proof (`fresh`: true), with the decisions the cuts made.
fn drilled(fresh: bool) -> (Body, u64) {
    let drills: Vec<Body> = (1..=9).map(drill).collect();
    let start = plate();
    let (body, calls) = session::profiled(|| {
        drills.into_iter().fold(start, |a, d| {
            let r = cut(a, d);
            if fresh {
                unproved(r)
            } else {
                r
            }
        })
    });
    (body, decisions(&calls))
}

#[test]
fn a_drilled_plate_proves_each_cut_result_once() {
    all_fixes();
    let (kept, reused) = drilled(false);
    let (edited, every) = drilled(true);
    assert_eq!(
        every, 17,
        "each cut proves its result, cuts 2 to 9 their edited first operand too"
    );
    assert_eq!(
        reused, 9,
        "the 8 results proved by the cut before are not proved again"
    );
    // the same body either way
    assert_eq!(kept.counts().unwrap(), edited.counts().unwrap());
    assert_eq!(
        kept.volume(1e-9).unwrap().to_bits(),
        edited.volume(1e-9).unwrap().to_bits()
    );
}

/// The decisions of cutting drill 2 from `first`, the plate less drill 1: the result's, and
/// `first`'s where it brings no proof that stands (drill 2 brings its template: none).
fn second_cut(first: Body) -> u64 {
    let d = drill(2);
    let (_, calls) = session::profiled(|| cut(first, d));
    decisions(&calls)
}

#[test]
fn a_proved_body_changed_since_is_proved_again() {
    all_fixes();
    // unchanged: the first cut's proof stands, so only the result is decided
    assert_eq!(second_cut(cut(plate(), drill(1))), 1);
    // transformed (here by the identity: any edit, through the body's lock, drops the proof
    // whatever it changes): decided again, then the result
    assert_eq!(second_cut(unproved(cut(plate(), drill(1)))), 2);
}

/// A copy of a proved body brings its proof: cut from, it is decided as often as the body
/// itself, and once less than the body with its proof dropped (the copy is not proved again).
#[test]
fn a_copy_of_a_proved_body_is_not_proved_again() {
    all_fixes();
    let proved = second_cut(cut(plate(), drill(1)));
    let copied = second_cut(cut(plate(), drill(1)).copy().unwrap());
    let dropped = second_cut(unproved(cut(plate(), drill(1))));
    assert_eq!(copied, proved);
    assert_eq!(copied + 1, dropped);
}

/// Under the default contract a boolean decides no volume's sign: it tests its operands and
/// its result for closure only.
#[test]
fn a_boolean_under_the_default_contract_proves_nothing() {
    all_fixes();
    let (a, d) = (plate(), drill(1));
    let (r, calls) = session::profiled(|| {
        solidcore_ops::boolean::boolean(a, d, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    });
    assert_eq!(decisions(&calls), 0);
    assert_eq!(
        r.counts().unwrap(),
        cut(plate(), drill(1)).counts().unwrap()
    );
}

#[test]
fn a_proof_made_under_other_fixes_is_not_taken() {
    all_fixes();
    let first = cut(plate(), drill(1));
    // the next call runs with one fillet fix fewer (one a box less a cylinder never reaches):
    // the proof was made with all of them
    let names = solidcore::kernel::UpstreamFixes::NAMES;
    let dropped = names
        .iter()
        .copied()
        .find(|n| n.starts_with("fillet_"))
        .unwrap();
    session::set_thread_fixes(names.iter().copied().filter(|n| *n != dropped)).unwrap();
    let decided = second_cut(first);
    all_fixes();
    // `first` decided again, then the result: one more than under the proof's own fixes
    assert_eq!(decided, 2);
}

/// A named read of a body.
type Read = (&'static str, Box<dyn Fn(&Body)>);

/// A pure read of the proved plate less drill 1, each of the measures that read the body
/// through a shared reference, with the record order of an identically built body (a body's
/// own `to_record` is an edit, which drops its proof).
fn reads() -> Vec<Read> {
    let (_, order) = cut(plate(), drill(1)).to_record().unwrap();
    let order2 = order.clone();
    let order3 = order.clone();
    let order4 = order.clone();
    let order5 = order.clone();
    vec![
        (
            "bounds",
            Box::new(|b: &Body| {
                b.bounds().unwrap();
            }),
        ),
        (
            "is_manifold_solid",
            Box::new(|b: &Body| {
                b.is_manifold_solid().unwrap();
            }),
        ),
        (
            "solid_count",
            Box::new(|b: &Body| {
                b.solid_count().unwrap();
            }),
        ),
        (
            "classify_point",
            Box::new(|b: &Body| {
                b.classify_point([50.0, 10.0, 5.0]).unwrap();
            }),
        ),
        (
            "classify_points",
            Box::new(|b: &Body| {
                b.classify_points(&[[50.0, 10.0, 5.0]]).unwrap();
            }),
        ),
        (
            "edge_length",
            Box::new(move |b: &Body| {
                b.edge_length(&order, 0, 1e-9).unwrap();
            }),
        ),
        (
            "edge_middle",
            Box::new(move |b: &Body| {
                b.edge_middle(&order2, 0).unwrap();
            }),
        ),
        (
            "vertex_distance",
            Box::new(move |b: &Body| {
                b.vertex_distance(&order3, 0, [1.0, 2.0, 3.0]).unwrap();
            }),
        ),
        // the mass measures read a body whose UV trims exist (a boolean's result has them)
        // through the shared door; one without makes them through the edit door
        (
            "mass_properties",
            Box::new(|b: &Body| {
                b.mass_properties(1e-9).unwrap();
            }),
        ),
        (
            "area",
            Box::new(|b: &Body| {
                b.area(1e-9).unwrap();
            }),
        ),
        (
            "face_area",
            Box::new(move |b: &Body| {
                b.face_area(&order4, 0, 1e-9).unwrap();
            }),
        ),
        (
            "face_centroid",
            Box::new(move |b: &Body| {
                b.face_centroid(&order5, 0, 1e-9).unwrap();
            }),
        ),
    ]
}

/// A body without its UV trim curves (dropped through the edit door) measures as one with
/// them: the mass measures make the trims through the edit door, then read as before.
#[test]
fn a_body_without_uv_trims_still_measures() {
    all_fixes();
    let with = cut(plate(), drill(1));
    let without = cut(plate(), drill(1));
    {
        let mut b = without.kernel();
        let uses: Vec<_> = b.edgeuses().ids().collect();
        for u in uses {
            b.edgeuse_mut(u).unwrap().uv_trim_curve = None;
        }
    }
    let (m, n) = (
        with.mass_properties(1e-9).unwrap(),
        without.mass_properties(1e-9).unwrap(),
    );
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
    assert!(
        near(m.volume, n.volume) && near(m.area, n.area),
        "{m:?} {n:?}"
    );
    for i in 0..3 {
        assert!(near(m.centroid[i], n.centroid[i]), "{m:?} {n:?}");
    }
    assert!(near(with.area(1e-9).unwrap(), without.area(1e-9).unwrap()));
    // the trims are made (each edge use's, or its mate's): the edit door ran
    let b = without.kernel();
    assert_eq!(
        solidcore::mass::integrator::properties::missing_uv_trim(&b, None).unwrap(),
        None
    );
}

/// A read through the shared door leaves the proof beside the body standing: the next proved
/// operation on it decides only its result (it dropped the proof when it went through the
/// edit door, and decided the body again).
#[test]
fn a_read_of_a_proved_body_keeps_its_proof() {
    all_fixes();
    for (name, read) in reads() {
        let first = cut(plate(), drill(1));
        read(&first);
        assert_eq!(second_cut(first), 1, "{name} dropped the proof");
    }
}

/// A read hands back the same body: its content is what it was, and its counts, volume and
/// bounds read the same after.
#[test]
fn a_read_leaves_the_body_as_it_was() {
    all_fixes();
    for (name, read) in reads() {
        let b = cut(plate(), drill(1));
        let (counts, volume, bounds) = (
            b.counts().unwrap(),
            b.volume(1e-9).unwrap().to_bits(),
            b.bounds().unwrap(),
        );
        let record = format!("{:?}", b.copy().unwrap().to_record().unwrap().0);
        read(&b);
        assert_eq!(b.counts().unwrap(), counts, "{name}");
        assert_eq!(b.volume(1e-9).unwrap().to_bits(), volume, "{name}");
        assert_eq!(b.bounds().unwrap(), bounds, "{name}");
        assert_eq!(
            format!("{:?}", b.copy().unwrap().to_record().unwrap().0),
            record,
            "{name}: its record changed"
        );
    }
}

/// The plate with a block across it, united under the proved contract: a body that holds
/// its proof, with straight inside corners along y at x = 45 and 55, z = 10.
fn stepped() -> Body {
    let block = make_box([45.0, 0.0, 10.0], [10.0, 20.0, 10.0]).unwrap();
    boolean_with(plate(), block, BooleanOp::Union, Contract::Proved)
        .unwrap()
        .unwrap()
}

/// Beads read their part on a copy (#21560): the part's proof stands, so the next proved cut
/// decides as often as it does on a part no bead was laid on. Laid through the body's lock
/// instead, the beads would drop the proof and the cut would prove the part again.
#[test]
fn beads_leave_the_part_s_proof_standing() {
    all_fixes();
    let edge = |b: &Body| {
        solidcore_ops::pick::edges(b, &[[45.0, 10.0, 10.0]], 1e-6)
            .unwrap()
            .unwrap()[0]
    };
    let untouched = stepped();
    edge(&untouched);
    let bare = second_cut(untouched);
    let part = stepped();
    let joint = Joint::Edge {
        body: 0,
        edge: edge(&part),
        legs: [3.0, 3.0],
        faces: None,
    };
    assert_eq!(beads(&[&part], &[joint], 0.0).unwrap().len(), 1);
    assert_eq!(second_cut(part), bare, "the beads dropped the part's proof");
}

/// solidcore#3714: attaching provenance (and replacing existing tags) leaves a body's proof and
/// primitive template intact, so the next proved boolean does not re-prove the tagged operand.
#[test]
fn attach_keeps_the_proof_and_primitive_template() {
    use solidcore_ops::provenance::{Carrier, Provenance, FIRST_ID};

    #[derive(Clone, Debug, PartialEq)]
    struct Tag(u32);
    impl Provenance for Tag {
        const ID: u64 = FIRST_ID + 101;
        fn split(&self, c: Option<&Self>) -> Option<Self> {
            Some(c.cloned().unwrap_or_else(|| self.clone()))
        }
        fn merge(&self, r: Option<&Self>) -> Option<Self> {
            Some(r.cloned().unwrap_or_else(|| self.clone()))
        }
        fn coincident(&self, o: Option<&Self>) -> Option<Self> {
            Some(o.cloned().unwrap_or_else(|| self.clone()))
        }
    }

    all_fixes();

    // 1. Proved boolean result: attaching and replacing tags keeps its Outward proof.
    let untouched = cut(plate(), drill(1));
    let bare_cut = second_cut(untouched);

    let tagged = cut(plate(), drill(1));
    let (_, order) = tagged.to_record().unwrap();
    let initial: Vec<_> = (0..order.faces.len())
        .map(|i| (Carrier::Face(i), Tag(i as u32)))
        .collect();
    tagged.attach(&order, initial).unwrap();
    let replaced: Vec<_> = (0..order.faces.len())
        .map(|i| (Carrier::Face(i), Tag(100 + i as u32)))
        .collect();
    tagged.attach(&order, replaced).unwrap();
    assert_eq!(
        second_cut(tagged),
        bare_cut,
        "attach dropped the proved body's proof"
    );

    // 2. Primitive body: attaching tags keeps its Template certificate too.
    let (_, bare_prim_calls) = session::profiled(|| cut(plate(), drill(1)));
    let bare_prim = decisions(&bare_prim_calls);

    let tagged_plate = plate();
    let (_, plate_order) = tagged_plate.to_record().unwrap();
    let plate_tags: Vec<_> = (0..plate_order.faces.len())
        .map(|i| (Carrier::Face(i), Tag(200 + i as u32)))
        .collect();
    tagged_plate.attach(&plate_order, plate_tags).unwrap();
    let (_, tagged_prim_calls) = session::profiled(|| cut(tagged_plate, drill(1)));
    assert_eq!(
        decisions(&tagged_prim_calls),
        bare_prim,
        "attach dropped the primitive body's template"
    );
}
