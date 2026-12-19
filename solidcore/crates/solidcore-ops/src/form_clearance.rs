//! Whether a Form keeps an offset from a body over its whole evaluated surface, and the smallest
//! raises that bring it there: the kernel's proof and search
//! ([`solidcore::form_clearance`]) on a copy of the body, so a cancelled call changes nothing.

use std::collections::BTreeMap;

use solidcore::form_clearance as kernel;
use solidcore::form_limit::ControlCage;
use solidcore_convert::{record_vec3, vec3};
use solidcore_record::Vec3;

use crate::body::Body;
use crate::contact::{copy_of, poisoned};
use crate::session::{run_on, Answer as Outcome};
use crate::Result;

pub use kernel::{raise::Raises, Answer, Want, Why, MAX_LOOKS};

/// The routine a cage is refused for before the kernel sees it.
const OP: &str = "form_clearance::cage";

impl Outcome for kernel::Clearance {}
impl Outcome for Raises {}

/// A Form's control cage: the surface is its Catmull–Clark limit.
#[derive(Clone, Debug, PartialEq)]
pub struct FormCage {
    /// Control points in millimetres, in the Form's own space.
    pub points: Vec<Vec3>,
    /// The Form's origin and axes in the body's space.
    pub placement: (Vec3, [Vec3; 3]),
    /// Faces as cycles of point indices, wound alike.
    pub faces: Vec<Vec<usize>>,
    /// Creased edges by their ends, with their sharpness.
    pub edges: Vec<([usize; 2], f64)>,
    /// Creased vertices with their sharpness.
    pub vertices: Vec<(usize, f64)>,
}

impl FormCage {
    /// The kernel's cage, in the body's space.
    ///
    /// # Errors
    /// `InvalidInput` for an edge or a vertex creased twice: which of the two sharpnesses the
    /// surface had would hang on their order. An edge is the same one from either end.
    fn kernel(&self) -> solidcore::Result<ControlCage> {
        let twice =
            || solidcore::SolidError::invalid_input(OP, "an edge or vertex is creased twice");
        let (origin, axes) = self.placement;
        let mut edges = BTreeMap::new();
        for &([a, b], sharpness) in &self.edges {
            if edges.insert([a.min(b), a.max(b)], sharpness).is_some() {
                return Err(twice());
            }
        }
        let mut vertices = BTreeMap::new();
        for &(vertex, sharpness) in &self.vertices {
            if vertices.insert(vertex, sharpness).is_some() {
                return Err(twice());
            }
        }
        let cage = ControlCage {
            points: self.points.iter().copied().map(vec3).collect(),
            faces: self.faces.clone(),
            edges,
            vertices,
            error: 0.0,
        };
        Ok(cage.placed(vec3(origin), axes.map(vec3)))
    }

    /// The faces whose surface moves when any of `points` does: those around them and the next
    /// ring.
    ///
    /// # Errors
    /// The kernel's refusal of a cage that is not one.
    pub fn moved_faces(&self, points: &[usize]) -> solidcore::Result<Vec<usize>> {
        let cage = self.kernel()?;
        Ok(cage
            .links()?
            .moved_faces(&cage, &points.iter().copied().collect()))
    }
}

/// How a Form stands against a body ([`Body::form_clearance`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clearance {
    /// Proved kept, measured broken, or neither.
    pub answer: Answer,
    /// Of the places measured the one that keeps the offset least: its signed distance from the
    /// material and where it is.
    pub least: Option<(f64, Vec3)>,
}

impl Body {
    /// Whether the evaluated Form over `faces` of `cage` keeps `want` from this body, proved for
    /// every point of it or not at all ([`solidcore::form_clearance`]). `looks` counts down the
    /// work that is left for all answers about one edit, from [`MAX_LOOKS`]; an answer takes at
    /// most half of it.
    ///
    /// # Errors
    /// [`crate::Error::Refused`] for a cage, faces or distances the kernel refuses;
    /// [`crate::Error::Cancelled`]; those of the session.
    pub fn form_clearance(
        &self,
        cage: &FormCage,
        faces: &[usize],
        want: Want,
        looks: &mut usize,
    ) -> Result<Clearance> {
        poisoned(&[self])?;
        let found = run_on("form_clearance::clearance", &[("target", self)], |k| {
            let cage = cage.kernel()?;
            let mut b = copy_of(k, self)?;
            kernel::clearance(k, &mut b, &cage, faces, want, looks)
        })?;
        Ok(Clearance {
            answer: found.answer,
            least: found.least.map(|(d, at)| (d, record_vec3(at))),
        })
    }

    /// The smallest raises that bring the evaluated Form over `faces` to `want` from this body,
    /// as far as a search finds ([`solidcore::form_clearance::raise`]). Each raise names the
    /// control points it moves and how far each goes, in the body's space, a millimetre of it.
    /// `looks` is as for [`Body::form_clearance`], and only that proves.
    ///
    /// # Errors
    /// As [`Body::form_clearance`], and for a raise of points that are not there.
    pub fn form_raises(
        &self,
        cage: &FormCage,
        faces: &[usize],
        want: Want,
        raises: &[Vec<(usize, Vec3)>],
        cap: f64,
        looks: &mut usize,
    ) -> Result<Raises> {
        poisoned(&[self])?;
        let raises: Vec<Vec<_>> = raises
            .iter()
            .map(|moves| moves.iter().map(|&(i, by)| (i, vec3(by))).collect())
            .collect();
        run_on("form_clearance::raises", &[("target", self)], |k| {
            let cage = cage.kernel()?;
            let mut b = copy_of(k, self)?;
            kernel::raise::raise(k, &mut b, &cage, faces, want, (&raises, cap), looks)
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::body::make_box;
    use crate::cancel::{within, CancelToken};

    fn panel(z: f64) -> FormCage {
        let mut cage = FormCage {
            points: Vec::new(),
            placement: (Vec3::ZERO, [Vec3::X, Vec3::Y, Vec3::Z]),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
        };
        for y in 0..5 {
            for x in 0..5 {
                cage.points.push(Vec3::new(f64::from(x), f64::from(y), z));
            }
        }
        for y in 0..4 {
            for x in 0..4 {
                let a = y * 5 + x;
                cage.faces.push(vec![a, a + 1, a + 6, a + 5]);
            }
        }
        cage
    }

    #[test]
    fn a_panel_over_a_box_is_kept_raised_and_stopped() {
        let body = make_box([-5.0, -5.0, -10.0], [20.0, 20.0, 10.0]).unwrap();
        let want = Want {
            offset: 1.0,
            tolerance: 0.005,
        };
        let looks = &mut { MAX_LOOKS };
        let all: Vec<usize> = (0..16).collect();
        let found = body.form_clearance(&panel(1.0), &all, want, looks).unwrap();
        assert_eq!(found.answer, Answer::Kept);
        // the same panel standing beside the box, which ends at x = 15: its z runs along X
        let mut beside = panel(1.0);
        let axes = [Vec3::Y, Vec3::Z, Vec3::X];
        for (x, answer) in [(15.0, Answer::Kept), (14.9, Answer::Broken)] {
            beside.placement = (Vec3::new(x, 0.0, -8.0), axes);
            let found = body.form_clearance(&beside, &all, want, looks).unwrap();
            assert_eq!(found.answer, answer, "{x}: {found:?}");
        }
        // a quarter lower, every control point may be lifted: by 0.25 mm each, no more
        let low = panel(0.75);
        let found = body.form_clearance(&low, &all, want, looks).unwrap();
        assert_eq!(found.answer, Answer::Broken);
        assert!((found.least.unwrap().0 - 0.75).abs() < 1e-9);
        let raises: Vec<_> = (0..25)
            .map(|i| vec![(i, Vec3::new(0.0, 0.0, 1.0))])
            .collect();
        let found = body
            .form_raises(&low, &all, want, &raises, 5.0, looks)
            .unwrap();
        assert!(found.enough, "{found:?}");
        assert!(found.raises.iter().all(|&r| r < 0.4), "{found:?}");
        assert_eq!(low.moved_faces(&[0]).unwrap(), [0, 1, 4, 5]);
        let token = CancelToken::default();
        token.cancel();
        let stopped = within(&token, || body.form_clearance(&low, &all, want, looks));
        assert!(
            matches!(stopped, Err(crate::Error::Cancelled)),
            "{stopped:?}"
        );
    }

    /// An edge creased once is the same edge from either end. Creased twice, the later entry
    /// would decide whether it is sharp: refused, as a vertex creased twice, by every entry.
    #[test]
    fn a_cage_creased_twice_at_one_place_is_refused() {
        let body = make_box([-5.0, -5.0, -10.0], [20.0, 20.0, 10.0]).unwrap();
        let want = Want {
            offset: 1.0,
            tolerance: 0.005,
        };
        let looks = &mut { MAX_LOOKS };
        let raises = [vec![(12, Vec3::new(0.0, 0.0, 1.0))]];
        let refused = |cage: &FormCage, looks: &mut usize| {
            let clearance = body.form_clearance(cage, &[5], want, looks);
            assert!(
                matches!(clearance, Err(crate::Error::Refused { .. })),
                "{clearance:?}"
            );
            let raised = body.form_raises(cage, &[5], want, &raises, 5.0, looks);
            assert!(
                matches!(raised, Err(crate::Error::Refused { .. })),
                "{raised:?}"
            );
            assert!(cage.moved_faces(&[12]).is_err());
        };
        for ends in [[6, 7], [7, 6]] {
            let mut once = panel(1.5);
            once.edges = vec![(ends, 10.0)];
            once.vertices = vec![(12, 2.0)];
            assert!(body.form_clearance(&once, &[5], want, looks).is_ok());
            assert!(once.moved_faces(&[12]).is_ok());
        }
        let mut edge = panel(1.5);
        edge.edges = vec![([6, 7], 10.0), ([7, 6], 0.0)];
        refused(&edge, looks);
        let mut vertex = panel(1.5);
        vertex.vertices = vec![(12, 2.0), (12, 0.0)];
        refused(&vertex, looks);
    }
}
