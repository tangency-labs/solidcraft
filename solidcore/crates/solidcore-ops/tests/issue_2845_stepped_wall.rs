//! #2845: rounds on a stepped wall. The union of a 4 mm wall on a 7 mm base, so the base stands
//! 3 mm proud of the wall as a ledge. The wall's edge and the ledge's both end on the back face
//! y = 20, an L, and share no vertex. Their rails run on past the edges' ends until they are
//! trimmed, and the crossing check read that run-on as a rail inside the other round's strip.
//! Its own test binary: the fix set is the process kernel's.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test: the closed form uses pi
use solidcore::math::det;

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

mod common;

use common::{all_fixes, built, edge_at, kernel_copy, volume};
use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::kernel::Kernel;
use solidcore::surface::procedural_blend::BlendRef;
use solidcore::topology::face;
use solidcore_ops::boolean::boolean;
use solidcore_ops::{
    blend, blend_with, make_box, session, Blend, BlendOptions, Body, BooleanOp, CheckLevel,
    Corners, EdgeOverflow,
};
use solidcore_record::brep::Brep as Record;
use std::io::Read as _;

const WALL: [f64; 3] = [20.0, 20.0, -19.0];
const LEDGE: [f64; 3] = [23.0, 20.0, -45.0];

fn stepped_wall() -> Body {
    let wall = make_box([16.0, -20.0, -40.0], [4.0, 40.0, 42.0]).unwrap();
    let base = make_box([16.0, -20.0, -50.0], [7.0, 40.0, 10.0]).unwrap();
    boolean(wall, base, BooleanOp::Union).unwrap().unwrap()
}

/// The two rounds are apart, each between faces square to it: each takes (1 - pi/4) r^2 per
/// length, over 42 + 10 mm.
fn closed_form(r: f64) -> f64 {
    9520.0 - (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 52.0
}

#[test]
fn both_rounds_that_fit_build_their_closed_form() {
    all_fixes();
    for r in [2.5, 3.0] {
        let b = stepped_wall();
        let edges = [edge_at(&b, WALL), edge_at(&b, LEDGE)];
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let v = volume(&b);
        assert!((v - closed_form(r)).abs() <= 1e-9 * v, "r {r}: {v}");
    }
}

/// Past the wall's 4 mm the round keeps the back face's inner edge
/// ([`keeping_the_inner_edge`]), as on the record body below.
#[test]
fn the_wall_alone_past_its_width_keeps_the_inner_edge() {
    all_fixes();
    for r in [4.5, 5.0, 6.0] {
        let b = stepped_wall();
        let e = edge_at(&b, WALL);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let v = volume(&b);
        assert!(
            (v - keeping_the_inner_edge(r)).abs() <= 1e-9 * v,
            "r {r}: {v}"
        );
    }
}

#[test]
fn the_same_on_the_default_kernel() {
    for r in [2.5, 3.0] {
        let body = stepped_wall();
        let edges = [edge_at(&body, WALL), edge_at(&body, LEDGE)];
        let (_, mut b) = kernel_copy(&body);
        let ids = edges.map(|i| b.edge_list()[i]);
        fillet_edges(&mut Kernel::default(), &mut b, &ids, r, 1, 1, 1.0).unwrap();
        let v = volume(&built(|_| Ok(b)));
        assert!((v - closed_form(r)).abs() <= 1e-9 * v, "r {r}: {v}");
    }
}

/// The case's record body (`fillets/12342-*`): the same L, each face's plane bounded to its
/// face (x 16..23 for the back face), as SolidCraft writes it; on the kernel rig's fix set.
fn recorded_stepped_wall() -> Body {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let path = format!(
        "{}/../solidcore/tests/kernel_cases/fillets/12342-round-wall-edge-r5-past-the-wall-refused.bodies.json.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b1"].clone()).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// The overflow trimmed at its crease (docs/generic-blend.md section 3.4), as a round rolling
/// past is: the round on the continued faces, centred on x = y = 20 - r, is trimmed at
/// its crease with the wall's inner face x = 16. Each section z in (-40, 2) loses the square
/// [16, 20] x [20 - r, 20] less the disc's part in it,
/// A(r) = 4 r - int_{r - 4}^{r} sqrt(r^2 - t^2) dt, over the wall's 42.
fn trimmed_at_its_crease(r: f64) -> f64 {
    let under = |u: f64| u / 2.0 * (r * r - u * u).max(0.0).sqrt() + r * r / 2.0 * det::asin(u / r);
    9520.0 - 42.0 * (4.0 * r - (under(r) - under(r - 4.0)))
}

/// The round past the 4 mm back face keeps that face's inner edge (x = 16, y = 20;
/// docs/generic-blend.md section 3.4, #30466): the ball is tangent to the outer face x = 20,
/// its centre x = 20 - r, and passes through the inner edge, its centre
/// y = 20 - xc with xc = sqrt(r^2 - (r - 4)^2). Each section z in (-40, 2) loses the region
/// above that arc, `A(r) = r xc - int_0^xc sqrt(r^2 - t^2) dt`, over the wall's 42. (On the
/// back face continued past the inner edge and trimmed at its crease with x = 16, it lost
/// 4 r - int_{r - 4}^{r} sqrt(r^2 - t^2) dt and swallowed that edge.)
fn keeping_the_inner_edge(r: f64) -> f64 {
    let under = |u: f64| u / 2.0 * (r * r - u * u).max(0.0).sqrt() + r * r / 2.0 * det::asin(u / r);
    let xc = (r * r - (r - 4.0) * (r - 4.0)).sqrt();
    9520.0 - 42.0 * (r * xc - under(xc))
}

/// Past the wall's width on the record body: the round's End on the ledge's top caps along
/// the back face's bottom edge, past that edge's end to the rail at x = 20 - r. That cap edge
/// is where the ledge top's extension meets the back face continued as itself. The back
/// face's plane, bounded to its face, did not reach x < 16, so the intersection failed and
/// the round failed with status 1001.
#[test]
fn the_recorded_wall_s_round_past_the_wall_overflows() {
    for r in [4.5, 5.0, 6.0] {
        let b = recorded_stepped_wall();
        let e = edge_at(&b, WALL);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let v = volume(&b);
        assert!(
            (v - keeping_the_inner_edge(r)).abs() <= 1e-9 * v,
            "r {r}: {v}"
        );
    }
}

/// Both rounds past the ledge's 3 mm on the record body (solidcraft#12342, case 2): the wall's
/// round keeps the back face's inner edge ([`keeping_the_inner_edge`]), as it does alone, now
/// that rounds of several edges keep the edges past their faces too (solidcraft#30568; before,
/// a round of several was trimmed at its crease, [`trimmed_at_its_crease`]), and the ledge's
/// takes its whole corner over its 10 mm. The two take material in z apart (the wall's over
/// z in (-40, 2), the ledge's below z = -40), so their volumes add. It failed with status
/// 1001: the wall's foot edge on the ledge's top (x = 20, z = -40) was imprinted, then split by
/// the ledge round's end arc, and only one piece kept the imprinted edge. On the record body it
/// was the piece past the arc, so the piece from the wall's rail to the arc, which fences the
/// ledge's top from what the wall's round takes off, was not imprinted: the trim took every
/// face. The same L made from boxes kept the other piece and built.
#[test]
fn the_recorded_wall_and_ledge_past_the_ledge_build() {
    for r in [4.5, 5.0, 6.0] {
        let b = recorded_stepped_wall();
        let edges = [edge_at(&b, WALL), edge_at(&b, LEDGE)];
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let v = volume(&b);
        let ledge = (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 10.0;
        let want = keeping_the_inner_edge(r) - ledge;
        assert!((v - want).abs() <= 1e-9 * v, "r {r}: {v} against {want}");
    }
}

/// At 3 < r <= 4, only the ledge round overflows its support. Each round cuts a
/// full quarter section over its own height. At the step, the wall's cut reaches
/// farther in y at each x where the ledge's cut extends under it: the circles have
/// the same y centre, and the wall circle's centre is 3 mm farther inboard in x.
fn check_pair_at_the_step(r: f64, expected_counts: [usize; 3]) {
    let b = recorded_stepped_wall();
    let edges = [edge_at(&b, WALL), edge_at(&b, LEDGE)];
    blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "r {r}: {report}");
    let want = closed_form(r);
    let v = volume(&b);
    assert!((v - want).abs() <= 1e-9 * want, "r {r}: {v} against {want}");
    assert_eq!(b.counts().unwrap(), expected_counts);
    // The record pairs the material and exterior uses of the same shell.
    assert_eq!(b.to_record().unwrap().0.shells.len(), 1);
    let brep = b.kernel();
    let rounds = brep
        .faces()
        .ids()
        .filter(|&f| {
            let s = face::surface(&brep, f).unwrap().unwrap();
            matches!(s.procedural_blend(), Some(BlendRef::Exact { .. }))
        })
        .count();
    assert_eq!(rounds, 2);
}

#[test]
fn pair_at_the_step_with_only_the_ledge_round_past_its_face() {
    // Five vertices on each outer section and six at the step. The two round
    // faces bring the total to ten. Euler gives 24 edges for the single shell.
    check_pair_at_the_step(3.5, [10, 24, 16]);
}

#[test]
fn pair_at_the_step_with_the_wall_round_reaching_its_rim() {
    // The top section at R4 has four vertices: the back segment vanishes.
    check_pair_at_the_step(4.0, [10, 23, 15]);
}

/// Rolling past (`EdgeOverflow::RollPast`, how fillets saved before #30466 build), the wall's
/// round past its 4 mm is trimmed at its crease with the wall's inner face
/// ([`trimmed_at_its_crease`]), on the boxes and on the record body.
#[test]
fn rolling_past_the_wall_alone_past_its_width_is_trimmed_at_its_crease() {
    all_fixes();
    let rolling = BlendOptions {
        edge_overflow: EdgeOverflow::RollPast,
        ..BlendOptions::default()
    };
    for r in [4.5, 5.0, 6.0] {
        for b in [stepped_wall(), recorded_stepped_wall()] {
            let e = edge_at(&b, WALL);
            blend_with(&b, Blend::Round, &[e], &[r], &[], Corners::Filled, rolling)
                .unwrap_or_else(|e| panic!("r {r}: {e}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
            let v = volume(&b);
            assert!(
                (v - trimmed_at_its_crease(r)).abs() <= 1e-9 * v,
                "r {r}: {v}"
            );
        }
    }
}
