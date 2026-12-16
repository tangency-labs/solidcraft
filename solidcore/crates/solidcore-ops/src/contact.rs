//! Contact between bodies: whether two bodies meet (share material or touch within a
//! tolerance) and the distance between their boundaries, each decided by the kernel's
//! certified bracket ([`solidcore::query::contact`]), and the flush-join contact points
//! ([`flush_contact_points`], [`solidcore::query::flush_contact`]). Ops passes the
//! tolerance on as the caller gives it and reads the kernel's verdict; it computes no
//! distance or plane test of its own.

use solidcore::geom::certified::Verdict;
use solidcore::kernel::Kernel;
use solidcore::query::contact::{self as c, Contact, Prepared};
use solidcore::query::flush_contact;
use solidcore::topology::brep::p3::brep_copy;
use solidcore::topology::Brep;
use solidcore::Point3;

use crate::body::Body;
use crate::session::{run_on, Answer};
use crate::{Error, Result};

impl Answer for Contact {}
impl Answer for Vec<Contact> {}
impl Answer for Vec<Point3> {}
impl Answer for Verdict {}

/// The bracket of the distance between two bodies' boundaries, at most the width asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// No point of either boundary is nearer the other than this.
    pub lower: f64,
    /// The distance of the witness points, rounded up.
    pub upper: f64,
    /// A point on each body `upper` apart, when one is known (the first on this body).
    pub witness: Option<[[f64; 3]; 2]>,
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::body::{make_box, make_cylinder};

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

    /// SCX catalogue 96: back-to-back faces in one plane are a contact only where they share
    /// area. The target's top is z = 10 over x 0..10; the tool's bottom, z = 10 over
    /// x dx..dx+10, shares the strip x dx..10 for dx < 10 (its centroid (dx + 5, 5, 10) is
    /// the contact), meets it along a side for dx = 10, and is apart beyond.
    #[test]
    fn flush_faces_are_a_contact_only_where_they_overlap() {
        let target = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        for (dx, contact) in [
            (0.0, true),
            (5.0, true),
            (9.5, true),
            (10.0, false),
            (20.0, false),
            (100.0, false),
        ] {
            let tool = make_box([dx, 0.0, 10.0], [10.0, 10.0, 10.0]).unwrap();
            let pts = flush_contact_points(&target, &tool).unwrap();
            if contact {
                assert_eq!(pts.len(), 1, "dx {dx}: {pts:?}");
                let [x, y, z] = *pts.first().unwrap();
                assert!(
                    (x - (dx + 5.0)).abs() < 1e-6
                        && (y - 5.0).abs() < 1e-6
                        && (z - 10.0).abs() < 1e-6,
                    "dx {dx}: {pts:?}"
                );
            } else {
                assert!(pts.is_empty(), "dx {dx}: {pts:?}");
            }
        }
    }

    /// A round face on a square one: a cylinder of radius 3 standing on the box's top
    /// (z = 10, x 0..10) with its axis at x = c covers x c-3..c+3 there. At c = 12 the disc
    /// reaches 1 past the box's side (contact at the disc's centre (12, 5, 10)); at c = 13
    /// it touches the side at one point, at c = 14 it is 1 clear: no contact.
    #[test]
    fn a_round_face_is_a_contact_only_where_it_overlaps() {
        let target = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        for (c, contact) in [(5.0, true), (12.0, true), (13.0, false), (14.0, false)] {
            let tool = make_cylinder([c, 5.0, 10.0], 3.0, 4.0).unwrap();
            let pts = flush_contact_points(&target, &tool).unwrap();
            if contact {
                assert_eq!(pts.len(), 1, "c {c}: {pts:?}");
                let [x, y, z] = *pts.first().unwrap();
                assert!(
                    (x - c).abs() < 1e-6 && (y - 5.0).abs() < 1e-6 && (z - 10.0).abs() < 1e-6,
                    "c {c}: {pts:?}"
                );
            } else {
                assert!(pts.is_empty(), "c {c}: {pts:?}");
            }
        }
    }

    /// Certified non-boolean interior disjointness accepts flush contact and rejects overlap.
    #[test]
    fn interiors_disjoint_distinguishes_flush_contact_from_overlap() {
        let a = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let flush = make_box([10.0, 0.0, 3e-5], [10.0, 10.0, 10.0]).unwrap();
        let overlap = make_box([9.9, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        assert_eq!(a.interiors_disjoint(&flush).unwrap(), Some(true));
        assert_eq!(a.interiors_disjoint(&overlap).unwrap(), Some(false));
    }
}
