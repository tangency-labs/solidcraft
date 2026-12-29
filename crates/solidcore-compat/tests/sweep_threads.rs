// Written for solidcorex. Apache-2.0.
//! Threaded bodies solidcore saved (PF1270): each screw-swept wall is built on its net, as the
//! pin builds it, its definition kept as data; the opened body and Booleans on it measure as
//! the pin's, at SolidCraft's thread tolerance and at a fine one. (Building the walls on
//! their definitions was measured and not taken: `Why::Sweep`.)
//!
//! The fixtures are a radius-5 rod, 20 long, with one turn of an M10x1.5-like V groove
//! (`tests/data/README.md`): one made at SolidCraft's thread tolerance (a ten-thousandth of
//! the pitch, its walls' bound 1.16e-4), one at 1e-6 (bound 9.3e-7). The pin's figures are
//! its `Body::volume(1e-9)` of the read body and of each Boolean.

#![allow(clippy::unwrap_used, clippy::panic)]

use scx_boolean::{BooleanOp, boolean};
use scx_brep::op::PlainCx;
use scx_brep::{Brep, Document};
use solidcraft_solidcore_compat::build::Why;
use solidcraft_solidcore_compat::{Limits, Opened, Trust, open, read};
use scx_mass::{MassSpec, RelAccuracy, mass};
use scx_num::frame::Frame;
use scx_num::units::Length;
use scx_num::vector3d::{Point3, Vec3};
use scx_surface::{Definition, Motion, Surface};
use scx_testkit::bodies::made::{block, cylinder};

/// At SolidCraft's tolerance.
const COARSE: &[u8] = include_bytes!("data/thread_rod_m10_one_turn.brep");
/// At 1e-6.
const FINE: &[u8] = include_bytes!("data/thread_rod_m10_one_turn_fine.brep");

fn opened(bytes: &[u8], doc: Document) -> Opened {
    let saved = read(bytes, &Limits::default()).unwrap();
    open(&saved.solid, Trust::Exact, &mut PlainCx::new().cx(&doc)).unwrap()
}

fn volume(b: &Brep, doc: Document) -> f64 {
    let mut px = PlainCx::new();
    let cx = px.cx(&doc);
    let spec = MassSpec::new(RelAccuracy::new(1e-10).unwrap()).with_about(Point3::ORIGIN);
    mass(b, &spec, cx.scratch, &mut cx.budget(), cx.stop)
        .unwrap()
        .volume
}

/// The screw sweeps among the body's faces.
fn screw_faces(b: &Brep) -> usize {
    b.faces()
        .filter(|f| {
            matches!(f.surface(), Surface::Procedural(p)
                if matches!(p.definition(), Definition::Sweep(s) if matches!(s.motion(), Motion::Screw(_))))
        })
        .count()
}

fn near(got: f64, want: f64, what: &str) {
    assert!(
        (got - want).abs() <= 1e-9 * want.abs(),
        "{what}: {got} against the pin's {want}"
    );
}

/// The three Booleans of the probe: half the rod cut away by a box, the groove's start cut
/// off by a slab, and a boss joined over its end, each against the pin's volume.
fn booleans(body: &Brep, doc: Document, want: [f64; 3]) {
    let fr = |x: f64, y: f64, z: f64| {
        Frame::new(
            Point3::new(x, y, z),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
        )
        .unwrap()
    };
    let mm = Length::from_mm;
    let tools = [
        (
            block(&fr(0.0, -8.0, -1.0), [8.0, 16.0, 22.0].map(mm), &doc)
                .unwrap()
                .body,
            BooleanOp::Subtract,
        ),
        (
            block(&fr(-8.0, -8.0, -1.0), [16.0, 16.0, 4.0].map(mm), &doc)
                .unwrap()
                .body,
            BooleanOp::Subtract,
        ),
        (
            cylinder(&fr(0.0, 0.0, 15.0), mm(8.0), mm(10.0), &doc)
                .unwrap()
                .body,
            BooleanOp::Union,
        ),
    ];
    for ((tool, op), want) in tools.iter().zip(want) {
        let r = boolean(body, tool, *op, &mut PlainCx::new().cx(&doc)).unwrap();
        near(volume(&r.body, doc), want, &format!("{op:?}"));
    }
}

/// SolidCraft's threads: each wall's net is 1.16e-4 from its definition, and the face is
/// built on the net, as the pin's.
#[test]
fn a_thread_at_solidcrafts_tolerance_keeps_its_nets() {
    let doc = Document::default();
    let o = opened(COARSE, doc);
    assert_eq!(screw_faces(&o.body), 0);
    assert_eq!(o.forms.len(), 4);
    assert!(o.forms.iter().all(|f| f.why == Why::Sweep));
    assert_eq!(o.stored.len(), 4);
    near(volume(&o.body, doc), 1561.1265046071471, "the rod");
    booleans(
        &o.body,
        doc,
        [780.5632523035736, 1331.9536010784336, 3179.04672120589],
    );
}

/// A thread made within 1e-6 (bound 9.3e-7): on its nets too, and as the pin's.
#[test]
fn a_finely_made_thread_keeps_its_nets_and_measures_as_the_pins() {
    let doc = Document::default();
    let o = opened(FINE, doc);
    assert_eq!(screw_faces(&o.body), 0);
    assert_eq!(o.forms.len(), 4);
    assert!(o.forms.iter().all(|f| f.why == Why::Sweep));
    assert_eq!(o.stored.len(), 4);
    near(volume(&o.body, doc), 1561.1265046071474, "the rod");
    booleans(
        &o.body,
        doc,
        [780.5632523035737, 1331.9536037130179, 3179.0467212058907],
    );
}
