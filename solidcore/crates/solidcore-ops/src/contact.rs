//! Contact between bodies: whether two bodies meet (share material or touch within a
//! tolerance) and the distance between their boundaries, each decided by the kernel's
//! certified bracket ([`solidcore::query::contact`]), and the flush-join contact points
//! ([`flush_contact_points`], [`solidcore::query::flush_contact`]). Ops passes the
//! tolerance on as the caller gives it and reads the kernel's verdict; it computes no
//! distance or plane test of its own.

use std::sync::Mutex;

use cad_geom::affine::IDENTITY;
use solidcore::geom::certified::Verdict;
use solidcore::kernel::Kernel;
use solidcore::query::contact::GapBody;
use solidcore::query::contact::{self as c, Contact, Prepared};
pub use solidcore::query::contact::{GapPlacement, PlacedGap};
use solidcore::query::flush_contact;
use solidcore::query::line_contact;
use solidcore::query::touching_faces::touching_faces;
use solidcore::topology::brep::mirror::transform_matrix;
use solidcore::topology::brep::p3::brep_copy;
use solidcore::topology::Brep;
use solidcore::Point3;

use crate::body::{Body, BodyStamp};
use crate::order::Order;
use crate::session::{run_on, with_body, Answer};
use crate::{Error, Result};

impl Answer for Contact {}
impl Answer for Vec<Contact> {}
impl Answer for Vec<Point3> {}
impl Answer for Verdict {}

/// A bracket of the distance between two bodies or between their boundaries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// No point of either operand is nearer the other than this.
    pub lower: f64,
    /// The distance of the witness points, rounded up.
    pub upper: f64,
    /// A point on each operand at most `upper` apart, when known (the first on this body).
    pub witness: Option<[[f64; 3]; 2]>,
}

/// What the kernel made ready of a body for its gaps at many placements ([`Body::placed_gap`]),
/// kept from one measurement to the next. Empty until the first; one that is in use elsewhere, or
/// was made of another body or of this one before a change, is made again.
#[derive(Default)]
pub struct GapReady(Mutex<Option<(BodyStamp, GapBody)>>);

impl GapReady {
    fn take(&self, now: &BodyStamp) -> Option<GapBody> {
        let (of, body) = self.0.lock().ok()?.take()?;
        (of == *now).then_some(body)
    }

    fn keep(&self, now: BodyStamp, body: Option<GapBody>) {
        if let Ok(mut held) = self.0.lock() {
            *held = body.map(|body| (now, body));
        }
    }
}

/// Run a contact search with the caller's remaining kernel polls. An explicit
/// cancellation keeps its own error even if it arrives at the fuel limit.
fn with_contact_fuel<T>(
    op: &'static str,
    remaining: &mut usize,
    f: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let token = if *remaining == usize::MAX {
        crate::cancel::CancelToken::after_polls(u64::MAX)
    } else {
        crate::cancel::CancelToken::with_fuel(*remaining as u64)
    };
    let result = crate::cancel::within(&token, f);
    *remaining =
        remaining.saturating_sub(usize::try_from(token.polls().unwrap_or(0)).unwrap_or(usize::MAX));
    if let Some((spent, limit)) = token.out_of_fuel() {
        if matches!(result, Err(Error::Cancelled))
            && crate::cancel::current().is_some_and(|caller| caller.is_explicitly_cancelled())
        {
            return result;
        }
        return Err(Error::OutOfFuel { op, spent, limit });
    }
    result
}

fn array(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// A copy of `body`'s kernel body, the body released at once: the contact test takes its
/// operands mutably (for its classifications' caches) and never edits the caller's, and a
/// body tested against itself is locked only once at a time.
pub fn copy_of(k: &mut Kernel, body: &Body) -> solidcore::Result<Brep> {
    let b = body.lock();
    brep_copy(k, &b)
}

/// The verdict as an answer: `Yes` meets, `No` does not, `Undecided` refused with the
/// bracket, which names the tolerance that would decide.
fn decided(contact: &Contact, other: usize) -> Result<bool> {
    match contact.verdict {
        Verdict::Yes => Ok(true),
        Verdict::No => Ok(false),
        Verdict::Undecided => Err(Error::ContactUndecided {
            other,
            lower: contact.lower,
            upper: contact.upper,
        }),
    }
}

/// Refuses when a panic interrupted an edit of one of `bodies`.
///
/// # Errors
/// The refusal of a body left half-edited.
pub fn poisoned(bodies: &[&Body]) -> Result<()> {
    if bodies.iter().any(|b| b.is_poisoned()) {
        return Err(Error::Internal(
            "contact: a body was left unfinished by an earlier panic".to_owned(),
        ));
    }
    Ok(())
}

impl Body {
    /// Enclose the greatest boundary penetration of either body inside the other.
    /// The kernel refines the bracket relative to `tol`. The caller decides how to
    /// use both bounds if the geometric search reaches its work limit.
    /// Returns `None` if an exact surface definition has no depth enclosure.
    ///
    /// # Errors
    /// Invalid operands, cancellation or exhausted caller fuel, and failures of
    /// the exact contact query.
    pub fn penetration(
        &self,
        other: &Body,
        tol: f64,
        remaining: &mut usize,
    ) -> Result<Option<(f64, f64)>> {
        const CALL: &str = "contact::penetration";

        poisoned(&[self, other])?;
        // The kernel bounds its subdivisions. Charge each poll to the caller's
        // budget, or just count it when the caller uses a deadline instead.
        with_contact_fuel(CALL, remaining, || {
            run_on(CALL, &[("a", self), ("b", other)], |k| {
                let a = copy_of(k, self)?;
                let b = copy_of(k, other)?;
                match c::penetration(k, &a, &b, tol) {
                    Err(solidcore::SolidError::Unsupported {
                        operation: "query::contact::penetration",
                        ..
                    }) => Ok(None),
                    depth => depth.map(Some),
                }
            })
        })
    }

    /// Whether this body and `other` meet at `tol` (the caller's: ops invents none): share
    /// material, or have boundaries within `tol` of each other
    /// ([`solidcore::query::contact::meets`]). Neither body changes; `other` may be this body.
    ///
    /// # Errors
    /// [`Error::ContactUndecided`] when the kernel's bracket does not decide it (`other` 0):
    /// the bracket, never read as either answer; [`Error::Refused`], in the kernel's words, for a
    /// tolerance not finite and positive or a body without faces; those of the session.
    pub fn meets(&self, other: &Body, tol: f64) -> Result<bool> {
        poisoned(&[self, other])?;
        let contact = run_on("contact::meets", &[("a", self), ("b", other)], |k| {
            let mut a = copy_of(k, self)?;
            let mut b = copy_of(k, other)?;
            c::meets(k, &mut a, &mut b, tol)
        })?;
        decided(&contact, 0)
    }

    /// [`Body::meets`] with little work: at most `splits` pairs of pieces are split past the
    /// first ones.
    ///
    /// # Errors
    /// [`Error::ContactUndecided`] where that does not decide it; those of [`Body::meets`].
    pub fn meets_within(&self, other: &Body, tol: f64, splits: usize) -> Result<bool> {
        poisoned(&[self, other])?;
        let contact = run_on("contact::meets", &[("a", self), ("b", other)], |k| {
            let mut a = copy_of(k, self)?;
            let mut b = copy_of(k, other)?;
            c::meets_within(k, &mut a, &mut b, tol, splits)
        })?;
        decided(&contact, 0)
    }

    /// [`Body::meets`] against each of `others`, each with its own tolerance, this body
    /// prepared once (its faces' pieces about the centre of its box,
    /// [`Prepared::about`]).
    ///
    /// # Errors
    /// [`Error::ContactUndecided`] for the first of `others` the kernel's bracket does not
    /// decide, by its index; those of [`Body::meets`].
    pub fn meets_each(&self, others: &[(&Body, f64)]) -> Result<Vec<bool>> {
        let mut bodies: Vec<&Body> = vec![self];
        bodies.extend(others.iter().map(|(b, _)| *b));
        poisoned(&bodies)?;
        let inputs: Vec<(&'static str, &Body)> = bodies.iter().map(|b| ("brep", *b)).collect();
        let contacts = run_on("contact::meets_each", &inputs, |k| {
            let mut a = copy_of(k, self)?;
            let prepared = Prepared::about(k, &a)?;
            let mut contacts = Vec::new();
            for (other, tol) in others {
                let mut b = copy_of(k, other)?;
                contacts.push(c::meets_prepared(k, &mut a, &prepared, &mut b, *tol)?);
            }
            Ok(contacts)
        })?;
        contacts
            .iter()
            .enumerate()
            .map(|(i, contact)| decided(contact, i))
            .collect()
    }

    /// The distance between this body's boundary and `other`'s, bracketed to at most `width`
    /// (relative to its upper end, absolute below 1;
    /// [`solidcore::query::contact::boundary_distance`]).
    ///
    /// # Errors
    /// [`Error::ContactUndecided`] (`other` 0) with the narrowest bracket reached, when the
    /// kernel's work runs out before `width`; [`Error::Refused`], in the kernel's words, for a
    /// width not finite and positive or a body without faces; those of the session.
    pub fn boundary_distance(&self, other: &Body, width: f64) -> Result<Gap> {
        poisoned(&[self, other])?;
        let contact = run_on(
            "contact::boundary_distance",
            &[("a", self), ("b", other)],
            |k| {
                let mut a = copy_of(k, self)?;
                let mut b = copy_of(k, other)?;
                c::boundary_distance(k, &mut a, &mut b, width)
            },
        )?;
        decided(&contact, 0)?;
        Ok(Gap {
            lower: contact.lower,
            upper: contact.upper,
            witness: contact.witness.map(|[p, q]| [array(p), array(q)]),
        })
    }

    /// The minimum gap between two solids where `placement` puts them. The bodies stand as they are:
    /// copies of them are moved, so a body measured at many placements is converted once.
    /// Returns the measured distance and world witness, or `None` beyond the cutoff.
    ///
    /// # Errors
    /// An undecided gap, exhausted caller fuel, or failures of the exact contact query.
    pub fn solid_gap(
        &self,
        other: &Body,
        placement: &GapPlacement,
        remaining: &mut usize,
    ) -> Result<Option<PlacedGap>> {
        const CALL: &str = "contact::solid_gap";
        poisoned(&[self, other])?;
        let contact = with_contact_fuel(CALL, remaining, || {
            run_on(CALL, &[("a", self), ("b", other)], |k| {
                let mut a = copy_of(k, self)?;
                let mut b = copy_of(k, other)?;
                let [frame_a, frame_b] = placement.frames();
                for (body, frame) in [(&mut a, frame_a), (&mut b, frame_b)] {
                    if frame != IDENTITY {
                        transform_matrix(k, body, &frame, true)?;
                    }
                }
                c::solid_gap(k, &mut a, &mut b, placement)
            })
        })?;
        placement
            .answer(contact)
            .map_err(|[lower, upper]| Error::ContactUndecided {
                other: 0,
                lower,
                upper,
            })
    }

    /// [`Body::solid_gap`] with what was made ready of the two bodies at other placements. The two
    /// stay in their own frames, so nothing of them is moved or made again. A gap this does not
    /// decide is left to [`Body::solid_gap`], which has the closed forms and moves both bodies.
    ///
    /// # Errors
    /// Those of [`Body::solid_gap`].
    pub fn placed_gap(
        &self,
        ready: &GapReady,
        (other, other_ready): (&Self, &GapReady),
        placement: &GapPlacement,
        remaining: &mut usize,
    ) -> Result<Option<PlacedGap>> {
        const CALL: &str = "contact::placed_gap";
        poisoned(&[self, other])?;
        let (now, other_now) = (self.stamp(), other.stamp());
        let (mut a, mut b) = (ready.take(&now), other_ready.take(&other_now));
        let contact = with_contact_fuel(CALL, remaining, || {
            run_on(CALL, &[("a", self), ("b", other)], |k| {
                for (body, made) in [(self, &mut a), (other, &mut b)] {
                    if made.is_none() {
                        let copy = copy_of(k, body)?;
                        *made = Some(GapBody::new(k, copy)?);
                    }
                }
                match (&mut a, &mut b) {
                    (Some(a), Some(b)) => c::placed_gap(k, a, b, placement),
                    _ => Ok(None),
                }
            })
        });
        ready.keep(now, a);
        other_ready.keep(other_now, b);
        let contact = match contact? {
            Some(contact) if contact.verdict != Verdict::Undecided => contact,
            _ => return self.solid_gap(other, placement, remaining),
        };
        placement
            .answer(contact)
            .map_err(|[lower, upper]| Error::ContactUndecided {
                other: 0,
                lower,
                upper,
            })
    }

    /// Whether this body and `other` are certified to share no interior volume without
    /// running a boolean ([`solidcore::query::contact::interiors_disjoint`]): `Some(true)`
    /// when certified disjoint or pure contact, `Some(false)` when real interior overlap is
    /// proved, `None` when undecided. Neither body changes.
    ///
    /// # Errors
    /// [`Error::Refused`] for a body without faces; those of the session.
    pub fn interiors_disjoint(&self, other: &Body) -> Result<Option<bool>> {
        poisoned(&[self, other])?;
        let verdict = run_on(
            "contact::interiors_disjoint",
            &[("a", self), ("b", other)],
            |k| {
                let mut a = copy_of(k, self)?;
                let mut b = copy_of(k, other)?;
                c::interiors_disjoint(k, &mut a, &mut b)
            },
        )?;
        Ok(match verdict {
            Verdict::Yes => Some(true),
            Verdict::No => Some(false),
            Verdict::Undecided => None,
        })
    }

    /// [`Self::interiors_disjoint`] with `remaining` kernel polls to spend: what it spent is
    /// taken off them.
    ///
    /// # Errors
    /// Those of [`Self::interiors_disjoint`], and [`Error::OutOfFuel`] where the polls ran out
    /// before the answer.
    pub fn interiors_disjoint_within(
        &self,
        other: &Body,
        remaining: &mut usize,
    ) -> Result<Option<bool>> {
        with_contact_fuel("contact::interiors_disjoint", remaining, || {
            self.interiors_disjoint(other)
        })
    }
}

/// Centroids of `tool`'s planar faces that lie back-to-back on a planar face of
/// `target` ([`solidcore::query::flush_contact::flush_contact_points`]). Neither body
/// changes. An empty list means there is no such contact, not a failure.
///
/// # Errors
/// Those of the session.
pub fn flush_contact_points(target: &Body, tool: &Body) -> Result<Vec<[f64; 3]>> {
    poisoned(&[target, tool])?;
    let points = run_on(
        "contact::flush_contact_points",
        &[("target", target), ("tool", tool)],
        |k| {
            let mut a = copy_of(k, target)?;
            let mut b = copy_of(k, tool)?;
            flush_contact::flush_contact_points(k, &mut a, &mut b)
        },
    )?;
    Ok(points.into_iter().map(array).collect())
}

/// A face of a body of several solids, against the faces of its other solids
/// ([`Body::touching_faces`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchingFace {
    /// A point inside the face where no face of another solid lies. `None` where one lies at every
    /// point tried.
    pub free: Option<[f64; 3]>,
    /// A point inside the face: `free`, or else one where another solid's face lies.
    pub point: Option<[f64; 3]>,
    /// Whether a face of another solid lies on part of it or all of it.
    pub touched: bool,
}

impl Body {
    /// Each face of this body, in the record's order, against the faces of its other solids
    /// ([`solidcore::query::touching_faces`]): two solids of one body that touch have faces that
    /// lie on each other, where a point names either. `None` where a face lies between two solids
    /// or bounds none. The body doesn't change.
    ///
    /// # Errors
    /// Those of [`with_body`].
    pub fn touching_faces(&self, order: &Order) -> Result<Option<Vec<TouchingFace>>> {
        let found = with_body("touching_faces", self, |k, b| {
            touching_faces(k, b, &order.faces)
        })?;
        Ok(found.map(|faces| {
            let face = |t: solidcore::query::touching_faces::TouchingFace| TouchingFace {
                free: t.free.map(array),
                point: t.point.map(array),
                touched: t.touched,
            };
            faces.into_iter().map(face).collect()
        }))
    }
}

/// Whether `a` and `b` have a pair of analytic faces (parallel cylinders, or a cylinder and a
/// plane) that touch along a tangent generator segment longer than `tol` within `tol`
/// ([`solidcore::query::line_contact::bodies_touch_along_line`]). Neither body changes.
///
/// # Errors
/// [`Error::Refused`] for a tolerance not finite and positive; those of the session.
pub fn bodies_touch_along_line(a: &Body, b: &Body, tol: f64) -> Result<bool> {
    poisoned(&[a, b])?;
    run_on(
        "contact::bodies_touch_along_line",
        &[("a", a), ("b", b)],
        |k| {
            let mut a = copy_of(k, a)?;
            let mut b = copy_of(k, b)?;
            line_contact::bodies_touch_along_line(k, &mut a, &mut b, tol)
        },
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::body::make_box;

    #[test]
    fn caller_cancellation_takes_precedence_over_the_depth_budget() {
        let a = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let b = make_box([8.0, 2.0, 2.0], [10.0, 10.0, 10.0]).unwrap();
        assert!(matches!(
            a.penetration(&b, 0.001, &mut 0),
            Err(Error::OutOfFuel { .. })
        ));
        let caller = crate::cancel::CancelToken::new();
        caller.cancel();
        let result = crate::cancel::within(&caller, || a.penetration(&b, 0.001, &mut 0));
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    }

    #[test]
    fn a_local_depth_budget_stop_does_not_spend_an_extra_caller_poll() {
        let a = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let b = make_box([8.0, 2.0, 2.0], [10.0, 10.0, 10.0]).unwrap();
        let caller = crate::cancel::CancelToken::with_fuel(1);
        let result = crate::cancel::within(&caller, || a.penetration(&b, 0.001, &mut 0));
        assert!(matches!(result, Err(Error::OutOfFuel { .. })), "{result:?}");
        assert_eq!(caller.polls(), Some(1));
    }

    /// Two 10 mm cubes that share the plane y = 10: the tool's bottom face is
    /// back-to-back on the target's top, and the contact is that face's centroid.
    #[test]
    fn a_box_sitting_on_another_has_one_flush_contact() {
        let target = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let tool = make_box([0.0, 10.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let pts = flush_contact_points(&target, &tool).unwrap();
        assert_eq!(pts.len(), 1, "{pts:?}");
        let [x, y, z] = *pts.first().unwrap();
        assert!(
            (x - 5.0).abs() < 1e-6 && (y - 10.0).abs() < 1e-6 && (z - 5.0).abs() < 1e-6,
            "{pts:?}"
        );
    }

    /// Two boxes that already overlap share no back-to-back flush face.
    #[test]
    fn overlapping_boxes_have_no_flush_contact() {
        let a = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let b = make_box([5.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let pts = flush_contact_points(&a, &b).unwrap();
        assert!(pts.is_empty(), "{pts:?}");
    }

    /// Certified non-boolean interior disjointness accepts flush contact and rejects overlap.
    #[test]
    fn interiors_disjoint_distinguishes_flush_contact_from_overlap() {
        let a = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let flush = make_box([10.0, 0.0, 3e-5], [10.0, 10.0, 10.0]).unwrap();
        let overlap = make_box([9.9, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        assert_eq!(a.interiors_disjoint(&flush).unwrap(), Some(true));
        assert_eq!(a.interiors_disjoint(&overlap).unwrap(), Some(false));

        // With enough polls the answer is the same, and they are charged; without, it is none.
        let mut remaining = 100_000;
        assert_eq!(
            a.interiors_disjoint_within(&flush, &mut remaining).unwrap(),
            Some(true)
        );
        assert!(remaining < 100_000);
        assert!(matches!(
            a.interiors_disjoint_within(&flush, &mut 1),
            Err(Error::OutOfFuel { limit: 1, .. })
        ));
    }

    /// solidcraft#33609: `flush_contact_points` must require positive-area in-plane overlap
    /// between the facing coplanar faces, not merely opposite normals on the same infinite plane.
    #[test]
    fn issue_33609_flush_contact_requires_face_overlap() {
        let target = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();

        // Exact #33609 cases: coplanar on z = 10, 10 mm and 100 mm to the side -> no contact.
        let side_10 = make_box([20.0, 0.0, 10.0], [10.0, 10.0, 10.0]).unwrap();
        assert!(
            flush_contact_points(&target, &side_10).unwrap().is_empty(),
            "10 mm aside must have no flush contact"
        );
        let side_100 = make_box([100.0, 0.0, 10.0], [10.0, 10.0, 10.0]).unwrap();
        assert!(
            flush_contact_points(&target, &side_100).unwrap().is_empty(),
            "100 mm aside must have no flush contact"
        );

        // Edge-touching only (x = 10, z = 10) and corner-touching only ((10, 10, 10)) -> no contact.
        let edge_touch = make_box([10.0, 0.0, 10.0], [10.0, 10.0, 10.0]).unwrap();
        assert!(
            flush_contact_points(&target, &edge_touch)
                .unwrap()
                .is_empty(),
            "edge-touching faces must have no flush contact"
        );
        let corner_touch = make_box([10.0, 10.0, 10.0], [10.0, 10.0, 10.0]).unwrap();
        assert!(
            flush_contact_points(&target, &corner_touch)
                .unwrap()
                .is_empty(),
            "corner-touching faces must have no flush contact"
        );

        // Tool face sitting strictly inside a through-hole of the target face (overlapping AABBs,
        // zero face overlap) -> no contact.
        let hole = make_box([2.0, 2.0, -1.0], [6.0, 6.0, 12.0]).unwrap();
        let ring = crate::boolean::boolean(
            make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap(),
            hole,
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let in_hole = make_box([3.0, 3.0, 10.0], [4.0, 4.0, 10.0]).unwrap();
        assert!(
            flush_contact_points(&ring, &in_hole).unwrap().is_empty(),
            "tool sitting inside target face hole must have no flush contact"
        );

        // Rotated 45-degree disjoint squares on z = 10 whose AABBs overlap -> no contact.
        let rot = crate::affine::rotation(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            std::f64::consts::FRAC_PI_4,
        )
        .unwrap();
        let rot_a = make_box([-2.0, -2.0, 0.0], [4.0, 4.0, 10.0]).unwrap();
        rot_a.transform(&rot).unwrap();
        let rot_b = make_box([2.2, -2.0, 10.0], [4.0, 4.0, 10.0]).unwrap();
        rot_b.transform(&rot).unwrap();
        assert!(
            flush_contact_points(&rot_a, &rot_b).unwrap().is_empty(),
            "disjoint rotated squares with overlapping AABBs must have no flush contact"
        );

        // Partial overlap where neither centroid lies inside the other face: [0,10]^2 vs [8,18]x[0,10].
        let partial = make_box([8.0, 0.0, 10.0], [10.0, 10.0, 10.0]).unwrap();
        let pts = flush_contact_points(&target, &partial).unwrap();
        assert_eq!(pts.len(), 1, "partial overlap: {pts:?}");
        let [x, y, z] = pts[0];
        assert!(
            (x - 13.0).abs() < 1e-6 && (y - 5.0).abs() < 1e-6 && (z - 10.0).abs() < 1e-6,
            "partial overlap centroid: {pts:?}"
        );

        // Asymmetric cross overlap where neither centroid ((5, 2, 10) vs (2, 5, 10)) nor any
        // vertex of either face lies inside the other: [0,10]x[1,3] vs [1,3]x[0,10] on z = 10
        // (overlap [1,3]^2, area 4 mm^2), exercising the curve-crossing midpoint path directly.
        let bar_x = make_box([0.0, 1.0, 0.0], [10.0, 2.0, 10.0]).unwrap();
        let bar_y = make_box([1.0, 0.0, 10.0], [2.0, 10.0, 10.0]).unwrap();
        let pts = flush_contact_points(&bar_x, &bar_y).unwrap();
        assert_eq!(pts.len(), 1, "cross overlap: {pts:?}");
        let [x, y, z] = pts[0];
        assert!(
            (x - 2.0).abs() < 1e-6 && (y - 5.0).abs() < 1e-6 && (z - 10.0).abs() < 1e-6,
            "cross overlap centroid: {pts:?}"
        );

        // Curved circular face: overlapping cylinder sitting on target top vs disjoint cylinder
        // grazing only at a tangent point (x = 12, R = 2 -> touches x = 10 at (10, 5, 10)).
        let overlap_cyl = crate::make_cylinder([11.0, 5.0, 10.0], 2.0, 5.0).unwrap();
        let pts = flush_contact_points(&target, &overlap_cyl).unwrap();
        assert_eq!(pts.len(), 1, "overlapping cylinder: {pts:?}");
        let [x, y, z] = pts[0];
        assert!(
            (x - 11.0).abs() < 1e-6 && (y - 5.0).abs() < 1e-6 && (z - 10.0).abs() < 1e-6,
            "overlapping cylinder centroid: {pts:?}"
        );
        let tangent_cyl = crate::make_cylinder([12.0, 5.0, 10.0], 2.0, 5.0).unwrap();
        assert!(
            flush_contact_points(&target, &tangent_cyl)
                .unwrap()
                .is_empty(),
            "tangent-only cylinder must have no flush contact"
        );
    }

    #[test]
    fn bodies_touch_along_line_distinguishes_line_from_point_and_gap() {
        let cyl_a = crate::make_cylinder([26.0, 0.0, -30.0], 5.0, 60.0).unwrap();
        // #34911: overlapping by one tolerance (0.00001 mm) over full or partial height,
        // both at x = 26 and at the origin.
        let cyl_one_tol = crate::make_cylinder([35.99999, 0.0, -30.0], 5.0, 60.0).unwrap();
        assert!(bodies_touch_along_line(&cyl_a, &cyl_one_tol, 1e-5).unwrap());

        let cyl_origin = crate::make_cylinder([0.0, 0.0, -30.0], 5.0, 60.0).unwrap();
        let cyl_origin_one_tol = crate::make_cylinder([9.99999, 0.0, -30.0], 5.0, 60.0).unwrap();
        assert!(bodies_touch_along_line(&cyl_origin, &cyl_origin_one_tol, 1e-5).unwrap());

        let cyl_short_tangent = crate::make_cylinder([36.0, 0.0, -10.0], 5.0, 20.0).unwrap();
        assert!(bodies_touch_along_line(&cyl_a, &cyl_short_tangent, 1e-5).unwrap());

        // Tilted short Ø10 discs (2 mm thick, height < radius) with axes along (1, 0, 1)/sqrt(2):
        // world-box span along the axis is [-5, 7], while the true common generator is [0, 2].
        let tilt = crate::affine::rotation(
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            std::f64::consts::FRAC_PI_4,
        )
        .unwrap();
        let disc_a = crate::make_cylinder([0.0, 0.0, 0.0], 5.0, 2.0).unwrap();
        disc_a.transform(&tilt).unwrap();
        let disc_b = crate::make_cylinder([0.0, 10.0, 0.0], 5.0, 2.0).unwrap();
        disc_b.transform(&tilt).unwrap();
        assert!(
            bodies_touch_along_line(&disc_a, &disc_b, 1e-5).unwrap(),
            "tilted short tangent discs must report line contact"
        );

        let tilted_wall = make_box([-10.0, 5.0, -1.0], [20.0, 5.0, 4.0]).unwrap();
        tilted_wall.transform(&tilt).unwrap();
        assert!(
            bodies_touch_along_line(&disc_a, &tilted_wall, 1e-5).unwrap(),
            "tilted short disc resting on a tilted plane must report line contact"
        );

        // Two separate point contacts along the same generator line must NOT read as a line:
        // a planar face on x = 5 with two pointed 45-degree teeth touching the generator (5, 0, z)
        // only at z = 2 and z = 10 (with a recess everywhere in between).
        let cyl_z = crate::make_cylinder([0.0, 0.0, -2.0], 5.0, 16.0).unwrap();
        let make_tooth = |z_tip: f64| {
            let b = make_box([5.0, 0.0, 0.0], [5.0, 2.0, 2.0]).unwrap();
            let rot_x = crate::affine::rotation(
                [5.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                -std::f64::consts::FRAC_PI_4,
            )
            .unwrap();
            b.transform(&rot_x).unwrap();
            let shift = crate::affine::translation([0.0, 0.0, z_tip]).unwrap();
            b.transform(&shift).unwrap();
            b
        };
        let backing = make_box([5.0, 1.0, 0.0], [5.0, 3.0, 12.0]).unwrap();
        let with_first = crate::boolean::boolean(backing, make_tooth(2.0), crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let two_teeth =
            crate::boolean::boolean(with_first, make_tooth(10.0), crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
        assert!(
            !bodies_touch_along_line(&cyl_z, &two_teeth, 1e-5).unwrap(),
            "two isolated vertex touches on a generator must not report line contact"
        );

        // End-to-end cylinders touching only at one point z = 30.
        let cyl_end_point = crate::make_cylinder([36.0, 0.0, 30.0], 5.0, 20.0).unwrap();
        assert!(!bodies_touch_along_line(&cyl_a, &cyl_end_point, 1e-5).unwrap());

        // Cylinders separated by more than tolerance.
        let cyl_apart = crate::make_cylinder([36.01, 0.0, -30.0], 5.0, 60.0).unwrap();
        assert!(!bodies_touch_along_line(&cyl_a, &cyl_apart, 1e-5).unwrap());

        // Two tangent spheres meet at a single point, not a line.
        let sphere_a = crate::make_sphere([0.0, 0.0, 0.0], 5.0).unwrap();
        let sphere_b = crate::make_sphere([10.0, 0.0, 0.0], 5.0).unwrap();
        assert!(!bodies_touch_along_line(&sphere_a, &sphere_b, 1e-5).unwrap());

        // Cylinder lying tangent along a planar box face meets along a line.
        let wall = make_box([31.0, -10.0, -20.0], [5.0, 20.0, 40.0]).unwrap();
        assert!(bodies_touch_along_line(&cyl_a, &wall, 1e-5).unwrap());
        assert!(bodies_touch_along_line(&wall, &cyl_a, 1e-5).unwrap());

        // Invalid tolerances are refused cleanly.
        assert!(bodies_touch_along_line(&cyl_a, &cyl_one_tol, 0.0).is_err());
        assert!(bodies_touch_along_line(&cyl_a, &cyl_one_tol, f64::NAN).is_err());
    }
}
