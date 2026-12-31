//! Not upstream (tangency-labs/solidcraft#39711): how deep the piece is that a boolean leaves out
//! which came out empty, or gave an operand back whole.
//!
//! A ring that touches a ball or a tube from inside, all round but for a hair, can stand out of it
//! by less than [`LOST_PIECE_DEPTH`]. Its intersection with that body is then the whole ring, and
//! what the body leaves of it nothing, as good as a boolean's tolerances tell. Where the ring
//! stands out by more, the same answers are wrong.

use solidcore::boolean::merge::p4::LOST_PIECE_DEPTH;
use solidcore::kernel::Kernel;
use solidcore::query::reach_past::reaches_past_at_most;
use solidcore::{Brep, Result as KernelResult};

use super::{lacks_no_piece_either_way, BooleanOp};

/// Whether the piece that `result` lacks of `a` op `b` is shown to be nowhere deeper than
/// [`LOST_PIECE_DEPTH`]. `result` is empty (`None`) or may be an operand given back whole.
///
/// Asked first is every point of the operands' boundaries that [`lacks_no_piece_either_way`] asks
/// about, but for those so near the other operand. That finds a piece that is thick, and none that
/// is thin and lies between the points. So then the exact faces are measured
/// ([`reaches_past_at_most`]).
///
/// # Errors
/// A cancellation or a spent work budget.
pub(super) fn leaves_out_a_sliver(
    k: &mut Kernel,
    result: Option<&Brep>,
    a: &Brep,
    b: &Brep,
    op: BooleanOp,
) -> KernelResult<bool> {
    if op == BooleanOp::Union && result.is_none()
        || !lacks_no_piece_either_way(k, (result, true), a, b, op, LOST_PIECE_DEPTH)?
    {
        return Ok(false);
    }
    for (of, other) in [(a, b), (b, a)] {
        match reaches_past_at_most(k, of, other, LOST_PIECE_DEPTH) {
            Ok(true) => return Ok(true),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(false) | Err(_) => {}
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::boolean;
    use crate::session;
    use crate::{make_cylinder, make_sphere, make_torus, Body};

    /// Makes a body, moved by so much.
    type Make = fn(f64) -> Body;

    /// A ring of radii 45 and 15 and a round body it touches, but for the offset `d`, which
    /// is how deep the piece is that a whole operand, or nothing, leaves out: 0.0001 mm is a
    /// sliver, 0.01 mm is not.
    #[test]
    fn a_hair_is_told_from_a_sliver_on_exact_faces() {
        let names = solidcore::kernel::UpstreamFixes::NAMES;
        session::set_thread_fixes(names.iter().copied()).unwrap();
        let ring: Make = |_| make_torus([0.0; 3], 45.0, 15.0).unwrap();
        let ball: Make = |d| make_sphere([0.0, -d, 0.0], 60.0).unwrap();
        let tube: Make = |d| make_cylinder([d, 0.0, -20.0], 60.0, 40.0).unwrap();
        let pipe: Make = |d| {
            let bore = make_cylinder([d, 0.0, -21.0], 20.0, 42.0).unwrap();
            let tube = make_cylinder([d, 0.0, -20.0], 60.0, 40.0).unwrap();
            let pipe = boolean(tube, bore, BooleanOp::Subtract);
            pipe.unwrap().unwrap()
        };
        let beside: Make = |d| make_sphere([20.0 + d, 0.0, 0.0], 10.0).unwrap();
        let bar: Make = |d| make_cylinder([d, 0.0, -20.0], 30.0, 40.0).unwrap();
        let inside: Make = |d| make_sphere([45.0 + d, 0.0, 0.0], 15.0).unwrap();
        let (cut, meet, join) = (BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Union);
        // what the result is: the first body, the second, or nothing
        for (what, a, b, op, result) in [
            ("ring in ball", ring, ball, meet, Some(0)),
            ("ball round ring", ball, ring, meet, Some(1)),
            ("ring less ball", ring, ball, cut, None),
            ("ball and ring", ball, ring, join, Some(0)),
            ("ring in tube", ring, tube, meet, Some(0)),
            ("ring less tube", ring, tube, cut, None),
            ("ring and tube", ring, tube, join, Some(1)),
            ("ring in pipe", ring, pipe, meet, Some(0)),
            ("ring less a ball beside it", ring, beside, cut, Some(0)),
            ("ring and a ball beside it", ring, beside, meet, None),
            ("bar less the ring round it", bar, ring, cut, Some(0)),
            ("ring less a bar in it", ring, bar, cut, Some(0)),
            ("ball in the ring", ring, inside, meet, Some(1)),
        ] {
            for (d, sliver) in [(1e-4, true), (1e-2, false)] {
                let (a, b) = (a(d), b(d));
                let shown = session::run("leaves_out_a_sliver", |k| {
                    let (a, b) = (a.lock(), b.lock());
                    let result = result.map(|i| if i == 0 { &*a } else { &*b });
                    Ok(Some(leaves_out_a_sliver(k, result, &a, &b, op)?))
                });
                assert_eq!(shown.unwrap(), Some(sliver), "{what}, {d} off");
            }
        }
        // what is left out, or too much, is all but a hair of the round body
        for round in [ball, beside, bar] {
            let (a, b) = (round(1e-4), ring(0.0));
            let shown = session::run("leaves_out_a_sliver", |k| {
                let (a, b) = (a.lock(), b.lock());
                Ok(Some(leaves_out_a_sliver(k, Some(&a), &a, &b, meet)?))
            });
            assert_eq!(shown.unwrap(), Some(false));
        }
    }
}
