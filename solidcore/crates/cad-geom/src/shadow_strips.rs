//! What covers a region seen along a direction: the part of a face that faces one way along a
//! direction `up`, and how much of its area lies under other faces further that way. Plain
//! numbers in, areas out: the caller chooses the faces, what may cover what and every
//! tolerance.
//!
//! The outlines are seen along `up` and the picture is cut into strips at every corner and
//! every crossing of two outlines. Within a strip each outline is a line, so what covers what
//! is a stack of four-sided pieces, settled by one height comparison each. No grid of samples,
//! so nothing is too narrow to be found.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion.
// Nothing but the tests calls this yet; `expect` warns once something does.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the function that shades a whole scene is not written yet"
    )
)]

mod seen;
mod strips;

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// The steps between two questions whether to stop.
const ASK_EVERY: u32 = 4096;

/// The directions a picture seen along `up` is measured in: right-handed and of length one.
#[derive(Clone, Copy, Debug)]
pub(super) struct View {
    /// Towards the viewer: heights are measured along it.
    pub(super) up: Vec3,
    /// Across the picture: the strips are cut at values of this coordinate.
    pub(super) x: Vec3,
    /// Along the strips.
    pub(super) y: Vec3,
}

impl View {
    /// A view along `up`; `None` if `up` has no direction.
    pub(super) fn along(up: Vec3) -> Option<View> {
        let up = up.normalized()?;
        let x = up.any_perp();
        Some(View {
            up,
            x,
            y: up.cross(x),
        })
    }

    fn is_finite(&self) -> bool {
        finite(self.up) && finite(self.x) && finite(self.y)
    }

    /// The view along `up` in which a cylinder's straight lines, along `axis`, run along the
    /// strips; `None` if the axis runs along `up`.
    pub(super) fn across(up: Vec3, axis: Vec3) -> Option<View> {
        let up = up.normalized()?;
        let y = (axis - up * axis.dot(up)).normalized()?;
        Some(View {
            up,
            x: y.cross(up),
            y,
        })
    }
}

/// The surface a [`Patch`] lies on.
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// A flat face.
    Plane {
        /// The normal, out of the material.
        normal: Vec3,
    },
    /// A face on a round cylinder.
    Cylinder {
        /// A point on the axis.
        origin: Vec3,
        /// The axis direction.
        axis: Vec3,
        /// The radius.
        radius: f64,
        /// 1.0 where the normal out of the material points away from the axis (a boss), -1.0
        /// where it points towards it (a hole).
        outward: f64,
    },
    /// A face that could not be read: only its bounds are known.
    Box,
}

/// One face, as far as this module needs it.
#[derive(Clone, Debug)]
pub struct Patch {
    /// The caller's number for the face.
    pub face: usize,
    /// Which of the body's separate solids the face belongs to.
    pub solid: usize,
    /// The surface it lies on.
    pub shape: Shape,
    /// Its outline as closed loops, each corner once, in order along the loop, the last
    /// joining the first. The caller closes any small gap between two edges as it makes a
    /// loop. A loop runs out and back along a seam, so it may have as few as two corners; a
    /// loop of fewer, or no loop at all, makes the patch unusable. For [`Shape::Box`], any
    /// loops whose corners include those of the box.
    pub rings: Vec<Vec<Vec3>>,
    /// How far the outline may lie from the true edge.
    pub error: f64,
}

impl Patch {
    /// Whether every number in it is finite.
    fn is_finite(&self) -> bool {
        let shape = match self.shape {
            Shape::Plane { normal } => finite(normal),
            Shape::Cylinder {
                origin,
                axis,
                radius,
                outward,
            } => finite(origin) && finite(axis) && radius.is_finite() && outward.is_finite(),
            Shape::Box => true,
        };
        shape && self.error.is_finite() && self.rings.iter().flatten().all(|p| finite(*p))
    }
}

/// The edges of a closed loop: each corner with the next, the last with the first.
fn around<T>(ring: &[T]) -> impl Iterator<Item = (&T, &T)> {
    ring.iter().zip(ring.iter().cycle().skip(1))
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// What the caller takes as equal, and how finely to work.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tolerances {
    /// The angle, in radians, within which a face runs along the view.
    #[cfg_attr(test, expect(dead_code, reason = "only walls are told apart by it"))]
    pub(super) angle: f64,
    /// How much further a face must lie to cover another.
    pub(super) height: f64,
    /// How wide an overlap must be to count.
    pub(super) overlap: f64,
    /// The parts a stretch of wall is divided into where it is tilted or round.
    #[cfg_attr(test, expect(dead_code, reason = "only walls are divided by it"))]
    pub(super) steps: usize,
}

/// Why a sum ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Halt {
    /// The caller asked to stop.
    Stopped,
    /// The limit on the work was used up.
    Spent,
}

/// Counts the steps of the work, against a limit, and asks now and then whether to stop.
pub struct Poll<'a> {
    stopped: &'a dyn Fn() -> bool,
    since: u32,
    left: Option<u64>,
    used: u64,
}

impl<'a> Poll<'a> {
    /// `stopped` says whether to stop; `limit` is the most steps allowed, `None` for no limit.
    pub fn new(stopped: &'a dyn Fn() -> bool, limit: Option<u64>) -> Poll<'a> {
        Poll {
            stopped,
            // So that the first step asks.
            since: ASK_EVERY,
            left: limit,
            used: 0,
        }
    }

    /// Counts `n` steps. It asks whether to stop on the first call, then every 4,096 steps.
    ///
    /// # Errors
    ///
    /// [`Halt::Stopped`] when asked to stop, [`Halt::Spent`] past the limit.
    pub fn tick(&mut self, n: u32) -> Result<(), Halt> {
        self.used = self.used.saturating_add(u64::from(n));
        self.since = self.since.saturating_add(n);
        if self.since >= ASK_EVERY {
            self.since = 0;
            if (self.stopped)() {
                return Err(Halt::Stopped);
            }
        }
        if let Some(left) = &mut self.left {
            let Some(rest) = left.checked_sub(u64::from(n)) else {
                *left = 0;
                return Err(Halt::Spent);
            };
            *left = rest;
        }
        Ok(())
    }

    /// The steps counted so far.
    #[must_use]
    pub fn used(&self) -> u64 {
        self.used
    }
}
