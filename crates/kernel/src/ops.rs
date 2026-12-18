//! The router's plain body edits whose dispatch moved up, as `solidcraft_kernel::ops`: joining
//! pieces apart from each other ([`join_pieces`], and the union of bodies found apart,
//! [`union_apart`], also at the crate root), asked of a registered kernel that holds every piece
//! first ([`solidcraft_kernel_api::HeldKernel::join_pieces`]), and the rigid transform
//! ([`transform`], also at the crate root). The rest of the module is solidcore's adapter's,
//! re-exported under the path it always had. solidcore's version stays the one implementation,
//! and the stub build keeps its stand-ins (`stub::body::ops`, `stub::body::transform`).

pub use solidcraft_kernel_solidcore::ops::*;

use solidcraft_kernel_api::record::Vec3;

use crate::{Body, Result};

/// Bodies apart from each other as one body of several pieces, their face sources carried: none
/// for no pieces, the one piece as it is.
///
/// # Errors
/// The kernel's refusal (records it cannot put side by side).
pub fn join_pieces(pieces: Vec<Body>) -> Result<Option<Body>> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Boolean);
    if let Some(made) = held_join(&pieces, false) {
        return made.map(Some);
    }
    crate::held_kernel::reran(JOIN, || solidcraft_kernel_solidcore::ops::join_pieces(pieces))
}

/// The union of `bodies` when no two of them meet or touch, as one body of several pieces, its
/// history over `bodies`; `None` when fewer than two are given, one is a mesh, or two of them are
/// not apart ([`solidcraft_kernel_solidcore::ops::union_apart`] decides). The pieces are joined
/// by a registered kernel that holds every one of them first, as [`join_pieces`].
///
/// # Errors
/// The kernel's refusal (bounds it cannot measure, records it cannot put side by side).
pub fn union_apart(bodies: &[Body]) -> Result<Option<Body>> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Boolean);
    solidcraft_kernel_solidcore::ops::union_apart_with(bodies, |bodies| match held_join(bodies, true) {
        Some(made) => made.map(Some),
        None => crate::held_kernel::reran(JOIN, || solidcraft_kernel_solidcore::join_apart(bodies)),
    })
}

/// Bodies apart from each other (the caller knows they are) as one body of several pieces, its
/// history over `bodies`; `None` for fewer than two, more than 10 000, or a mesh among them.
/// The pieces are joined by a registered kernel that holds every one of them first, as
/// [`join_pieces`]; else solidcore's ([`solidcraft_kernel_solidcore::join_apart`]).
///
/// # Errors
/// The kernel's refusal (records it cannot put side by side).
pub fn join_apart(bodies: &[Body]) -> Result<Option<Body>> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Boolean);
    if bodies.len() > 10_000 {
        return Ok(None);
    }
    if let Some(made) = held_join(bodies, true) {
        return made.map(Some);
    }
    crate::held_kernel::reran(JOIN, || solidcraft_kernel_solidcore::join_apart(bodies))
}

/// The name the route and the counts give joining pieces.
const JOIN: &str = "join pieces";

/// `pieces` joined by the registered kernel the route asks first, when it holds (or imports)
/// every one: adopted with each face's construction source carried, and the history kept when
/// `with_history` ([`solidcraft_kernel_solidcore::adopt::joined_pieces`]). `None` when there are fewer
/// than two pieces, one is a mesh, no kernel is asked, or it does not hold a piece or take the
/// join (counted): solidcore joins them then.
fn held_join(pieces: &[Body], with_history: bool) -> Option<Result<Body>> {
    if pieces.len() < 2 || pieces.iter().any(Body::is_mesh) {
        return None;
    }
    let bodies: Vec<&Body> = pieces.iter().collect();
    let operands = match crate::held_kernel::holds_all(&bodies, JOIN)? {
        Ok(operands) => operands,
        Err(e) => return Some(Err(e)),
    };
    let held: Vec<&dyn solidcraft_kernel_api::HeldBody> = operands.iter().map(crate::held_kernel::Operand::held).collect();
    let made = crate::held_kernel::ask(JOIN, |k| k.join_pieces(&held))?;
    Some(made.and_then(|made| solidcraft_kernel_solidcore::adopt::joined_pieces(made, &bodies, with_history)))
}

/// `body` turned by `angle` radians about `axis` through `origin`, then moved by `translate`.
///
/// A body another kernel holds is moved in that kernel when it moves it exactly
/// ([`solidcraft_kernel_api::HeldBody::moved`]): solidcore's adapter asks the held body, as it
/// does for every rigid motion, so the router does not ask it again here.
///
/// # Errors
/// The kernel's refusal (a motion that is not finite, a zero rotation axis).
pub fn transform(body: &Body, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Body> {
    solidcraft_kernel_solidcore::ops::transform(body, translate, origin, axis, angle)
}

#[cfg(all(test, feature = "backend-loopback"))]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// With the loopback registered as the kernel the router asks first, pieces it holds are
    /// joined by it, held by it, with solidcore's faces and construction sources: a plain join
    /// keeps no history, as solidcore's keeps none; the union of bodies found apart and the join of bodies known
    /// apart keep solidcore's history, renumbered through its topology. No piece's record is read.
    #[test]
    fn a_registered_kernel_joins_the_pieces_it_holds() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let boxes = || {
            vec![
                crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap(),
                crate::box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(25.0, 5.0, 5.0)).unwrap(),
                crate::cylinder(Vec3::new(50.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 8.0).unwrap(),
            ]
        };
        let want = (join_pieces(boxes()).unwrap().unwrap(), union_apart(&boxes()).unwrap().unwrap(), join_apart(&boxes()).unwrap().unwrap());
        let held: Vec<Body> = boxes().into_iter().map(hold).collect();
        let got = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (join_pieces(held.clone()).unwrap().unwrap(), union_apart(&held).unwrap().unwrap(), join_apart(&held).unwrap().unwrap())
        });
        for (what, got, want) in [("join_pieces", &got.0, &want.0), ("union_apart", &got.1, &want.1), ("join_apart", &got.2, &want.2)] {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history (none for a plain join)");
            assert!(want.face_sources().is_some_and(|s| s.iter().any(Option::is_some)), "{what}: the primitives' faces have sources");
            assert_eq!(got.face_sources(), want.face_sources(), "{what}: each face's source carried from its piece");
        }
        assert!(got.0.history().is_none() && got.1.history().is_some() && got.2.history().is_some());
        for piece in &held {
            assert!(!piece.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
        }
    }

    /// A cut that leaves a plate thinner than its coarse file's accuracy, its flag left unread:
    /// a registered kernel's boolean that answers without cutting does not answer for it.
    #[test]
    fn an_unread_near_coincidence_is_not_a_registered_kernels_boolean_s() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, hold};
        let cube = |x: f64, height: f64| crate::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 10.0, 10.0, height)).unwrap();
        let text = crate::step_export(&[&cube(0.0, 10.0)], "SolidCraft").unwrap();
        let marker = "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(";
        let at = text.find(marker).unwrap() + marker.len();
        let end = at + text[at..].find(')').unwrap();
        let coarse = crate::step_import(&format!("{}1.E-2{}", &text[..at], &text[end..])).unwrap().bodies.remove(0).body;
        assert!(crate::boolean(&coarse, &cube(0.0, 9.996), BoolOp::Cut).unwrap().is_none());
        let (a, b) = (hold(cube(0.0, 10.0)), hold(cube(30.0, 10.0)));
        let common = crate::held_kernel::with(Arc::new(LoopbackKernel), || crate::boolean(&a, &b, BoolOp::Intersect).unwrap());
        assert!(common.is_none());
        assert!(!crate::take_empty_near_coincident());
    }

    /// Two bodies that touch are not apart: the union is not a join, and no kernel is asked.
    #[test]
    fn bodies_that_touch_are_not_joined() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, hold};
        let a = hold(crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap());
        let b = hold(crate::box_solid(Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 10.0)).unwrap());
        let joined = crate::held_kernel::with(Arc::new(LoopbackKernel), || union_apart(&[a, b]).unwrap());
        assert!(joined.is_none());
    }
}
