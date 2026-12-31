//! Solids proved apart along a direction of their own (not upstream): [`crate::boolean::apart`]'s
//! proof where the boxes of two shells along the world's axes come together though the shells do
//! not, as those of two pins side by side on a plate turned out of the level do.
//!
//! Two shells are apart where all of one lies farther than the margin past all of the other along
//! one direction. How far a shell reaches along a direction is the most any of its faces does
//! ([`crate::query::face::reach`], the same proof as the boxes', along any direction). The
//! directions tried are few and read from the shells themselves ([`directions`]), so a pattern
//! turned any way is told apart as the level one is. The vertices of a shell lie in it, so along
//! a direction where they already come together nothing else is measured, and two solids that
//! touch cost little more than that.
//!
//! Deviations: not upstream.

use crate::error::Result;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::query::face::p1::probe;
use crate::query::face::reach::{most, proved_face_hulls, Held};
use crate::surface::surface::SurfaceKind;
use crate::topology::{vertex, Brep, FaceId};

/// The most axes, and the most plane normals, read of one shell: enough for a hexagonal bar.
const MOST_DIRECTIONS: usize = 4;

/// Two unit vectors whose cross product is shorter than this are taken as one direction. It only
/// chooses what is tried.
const ONE_DIRECTION: f64 = 1e-6;

/// What the proof reads of a shell before any of its faces is measured.
#[derive(Default)]
struct Outline {
    vertices: Vec<Point3>,
    /// The axes of its cones and cylinders: a point on each and its direction.
    axes: Vec<(Point3, Vec3)>,
    /// The normals of its planes.
    normals: Vec<Vec3>,
}

/// One shell of a side; each part is read when first asked for.
struct Shell<'a> {
    faces: &'a [FaceId],
    outline: Option<Outline>,
    parts: Parts,
}

/// The parts that hold a shell.
enum Parts {
    Unread,
    /// Some face has no proved reach.
    NotProved,
    Proved(Vec<Held>),
}

/// The shells of one of two solids that may be apart.
pub(super) struct Side<'a> {
    b: &'a Brep,
    shells: Vec<Shell<'a>>,
    scratch: Option<Brep>,
}

impl<'a> Side<'a> {
    /// The shells `shells` (faces of `b`), nothing read yet.
    pub(super) fn new(b: &'a Brep, shells: &'a [Vec<FaceId>]) -> Self {
        Self {
            b,
            shells: shells
                .iter()
                .map(|faces| Shell {
                    faces,
                    outline: None,
                    parts: Parts::Unread,
                })
                .collect(),
            scratch: None,
        }
    }

    /// The outline of shell `i`; `None` when there is no such shell or a read fails.
    ///
    /// # Errors
    /// A cancellation.
    fn outline(&mut self, i: usize) -> Result<Option<&Outline>> {
        let Some(shell) = self.shells.get_mut(i) else {
            return Ok(None);
        };
        if shell.outline.is_none() {
            shell.outline = outline_of(self.b, shell.faces)?;
        }
        Ok(shell.outline.as_ref())
    }

    /// The parts that hold shell `i`; `None` when a face of it has none.
    ///
    /// # Errors
    /// A cancellation.
    fn held(&mut self, k: &Kernel, i: usize) -> Result<Option<&[Held]>> {
        let Some(shell) = self.shells.get_mut(i) else {
            return Ok(None);
        };
        if matches!(shell.parts, Parts::Unread) {
            let mut all = Vec::new();
            shell.parts = Parts::NotProved;
            for &f in shell.faces {
                k.check_cancelled(super::apart::OP)?;
                let Some(parts) = proved_face_hulls(k, self.b, f, &mut self.scratch)? else {
                    return Ok(None);
                };
                all.extend(parts);
            }
            shell.parts = Parts::Proved(all);
        }
        Ok(match &shell.parts {
            Parts::Proved(all) => Some(all),
            Parts::Unread | Parts::NotProved => None,
        })
    }
}

/// Whether shell `i` of `ours` is proved farther than `margin` from shell `j` of `theirs` along
/// one of their [`directions`]; with `whole` unset, only whether their vertices leave that open.
///
/// # Errors
/// A cancellation.
pub(super) fn apart_across(
    k: &Kernel,
    (ours, i): (&mut Side<'_>, usize),
    (theirs, j): (&mut Side<'_>, usize),
    margin: f64,
    whole: bool,
) -> Result<bool> {
    let (Some(p), Some(q)) = (ours.outline(i)?, theirs.outline(j)?) else {
        return Ok(false);
    };
    let past = |d: Vec3| {
        let reach = |o: &Outline, d: Vec3| most(o.vertices.iter().map(|v| v.dot(d)));
        // of a shell without vertices minus infinity: nothing is ruled out
        -reach(q, -d) - reach(p, d) > margin
    };
    let mut open = directions(p, q).flat_map(|d| [d, -d]).filter(|&d| past(d));
    if !whole {
        return Ok(open.next().is_some());
    }
    let open: Vec<Vec3> = open.collect();
    if open.is_empty() {
        return Ok(false);
    }
    let (Some(a), Some(b)) = (ours.held(k, i)?, theirs.held(k, j)?) else {
        return Ok(false);
    };
    let reach = |held: &[Held], d: Vec3| most(held.iter().map(|h| h.reach(d)));
    Ok(open
        .into_iter()
        .any(|d| -reach(b, -d) - reach(a, d) > margin))
}

/// The directions, as unit vectors, along which two shells are tried: from an axis of one to an
/// axis of the other, square to both; between the middles of their vertices, square to each axis
/// and as it is; along each axis; and along each plane's normal. A fixed number at most.
fn directions<'a>(p: &'a Outline, q: &'a Outline) -> impl Iterator<Item = Vec3> + 'a {
    let between = middle(&q.vertices) - middle(&p.vertices);
    let axes = || p.axes.iter().chain(&q.axes).map(|&(_, a)| a);
    let across = p.axes.iter().flat_map(move |&(at, a)| {
        q.axes.iter().map(move |&(to, b)| {
            let crossed = a.cross(b);
            if crossed.length() > ONE_DIRECTION {
                crossed
            } else {
                square_to(to - at, a)
            }
        })
    });
    across
        .chain(axes().map(move |a| square_to(between, a)))
        .chain([between])
        .chain(axes())
        .chain(p.normals.iter().chain(&q.normals).copied())
        .filter_map(crate::geom::certified::unit)
}

/// The part of `v` square to unit `a`.
fn square_to(v: Vec3, a: Vec3) -> Vec3 {
    v - a * v.dot(a)
}

/// The middle of the box of `points`; the origin for none.
fn middle(points: &[Point3]) -> Point3 {
    let along = |d: Vec3| {
        let (hi, lo) = (
            most(points.iter().map(|p| p.dot(d))),
            -most(points.iter().map(|p| -p.dot(d))),
        );
        d * (0.5 * (lo + hi))
    };
    if points.is_empty() {
        return Point3::new(0.0, 0.0, 0.0);
    }
    along(Vec3::new(1.0, 0.0, 0.0))
        + along(Vec3::new(0.0, 1.0, 0.0))
        + along(Vec3::new(0.0, 0.0, 1.0))
}

/// The outline of `faces` of `b`; `None` when a read fails.
///
/// # Errors
/// A cancellation.
fn outline_of(b: &Brep, faces: &[FaceId]) -> Result<Option<Outline>> {
    let mut o = Outline::default();
    let differ = |x: Vec3, d: Vec3| x.cross(d).length() > ONE_DIRECTION;
    for &f in faces {
        let (Some(Some(surface)), Some(vertices)) = (
            probe(crate::topology::face::p2::surface(b, f))?,
            probe(crate::query::face::p2::face_vertices(b, f, false, None))?,
        ) else {
            return Ok(None);
        };
        for v in vertices {
            let Some(p) = probe(vertex::point(b, v))? else {
                return Ok(None);
            };
            o.vertices.push(p);
        }
        match surface.kind() {
            SurfaceKind::Cone(cone) if o.axes.len() < MOST_DIRECTIONS => {
                let (at, a) = (cone.rev.position.origin(), cone.rev.position.z_axis());
                if o.axes.iter().all(|&(_, x)| differ(x, a)) {
                    o.axes.push((at, a));
                }
            }
            SurfaceKind::Plane(plane) if o.normals.len() < MOST_DIRECTIONS => {
                let n = plane.position().z_axis();
                if o.normals.iter().all(|&x| differ(x, n)) {
                    o.normals.push(n);
                }
            }
            _ => {}
        }
    }
    Ok(Some(o))
}
