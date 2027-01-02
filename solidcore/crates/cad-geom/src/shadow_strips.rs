//! What covers the faces of a scene seen along a direction `up`: of each face, how much of
//! its area is free further along `up`, how much the other way, and how much lies under other
//! faces. A face that runs along `up` is a wall: the part of it covered both ways is found.
//! Plain numbers in, areas out: the caller chooses the faces and every tolerance.
//!
//! [`shade`] takes a whole scene. It chooses what may cover what, and finds the candidates
//! with a grid over the picture.
//!
//! For a face that faces up or down, the outlines are seen along `up` and the picture is cut
//! into strips at every corner and every crossing of two outlines. Within a strip each outline
//! is a line, so what covers what is a stack of four-sided pieces, settled by one height
//! comparison each. No grid of samples, so nothing is too narrow to be found. A wall is walked
//! from end to end just off its surface instead.
//!
//! Planes and cylinders are measured as they are. [`triangles`] and [`patches`] turn any other
//! surface into flat pieces first.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion.

mod grid;
mod pieces;
mod seen;
mod strips;
mod walls;

use std::collections::BTreeSet;
use std::ops::Range;

use cad_values::Vec3;

use self::grid::{Grid, Rect};
pub use self::pieces::{Corner, Reading, Triangle, Trimmed, patches, triangles};
use self::seen::Seen;
use self::strips::{Covered, covered};
use self::walls::{footprint, is_wall, side_of, stuck};
use crate::vec_geom::{EPS, Vec3Geom as _, line_point_distance};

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
        /// A point of the plane. A corner of the outline may lie a little off it, which on a
        /// steep plane is a long way up or down.
        on: Vec3,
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
    /// A flat piece of a curved face, all its corners in one plane.
    Piece {
        /// The normal of the piece itself, out of the material.
        normal: Vec3,
        /// The side the curved face's own normals are on. Where the face turns over, the piece
        /// itself may lean the other way.
        faces: Vec3,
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
    /// How far the outline may lie from the true edge. Give it above 0, for a flat face with
    /// straight edges too: a wall looks three times this far off itself for what covers it,
    /// and at 0 a face that ends at the wall may be missed.
    pub error: f64,
}

impl Patch {
    /// Whether every number in it is finite.
    fn is_finite(&self) -> bool {
        let shape = match self.shape {
            Shape::Plane { normal, on } => finite(normal) && finite(on),
            Shape::Cylinder {
                origin,
                axis,
                radius,
                outward,
            } => finite(origin) && finite(axis) && radius.is_finite() && outward.is_finite(),
            Shape::Piece { normal, faces } => finite(normal) && finite(faces),
            Shape::Box => true,
        };
        shape && self.error.is_finite() && self.rings.iter().flatten().all(|p| finite(*p))
    }
}

/// One entry of a scene.
#[derive(Clone, Debug)]
pub enum Part {
    /// A face read from its surface and outline: it is measured, and covers others.
    Exact(Patch),
    /// A curved face as the flat pieces that [`patches`] gives. It is measured as one face, and
    /// its pieces may cover each other. With no piece at all, or one that can't be used, all of
    /// it is unread.
    Pieces(Vec<Patch>),
    /// A face that could not be read: it is not measured, and may cover others anywhere in
    /// the box from `low` to `high`. A box that is not finite, or whose `low` lies above its
    /// `high`, stands for one as large as the whole scene.
    Unread {
        /// The caller's number for the face.
        face: usize,
        /// Which of the body's separate solids the face belongs to.
        solid: usize,
        /// The least coordinates of its bounds.
        low: Vec3,
        /// The greatest.
        high: Vec3,
    },
}

/// The areas of one face, on its own surface. `up`, `down`, `edge_on`, `blocked` and `unsure`
/// add up to the whole face.
#[derive(Clone, Debug, PartialEq)]
pub struct Shaded {
    /// Facing up, with nothing further up.
    pub up: f64,
    /// Facing down, with nothing further down.
    pub down: f64,
    /// Of a wall, free at least one way.
    pub edge_on: f64,
    /// Covered: from the side it faces, or for a wall both ways.
    pub blocked: f64,
    /// What only a face that could not be read may cover.
    pub unsure: f64,
    /// `false` when a wall was measured in steps, as where it or what lies over or under it is
    /// round, or by heights that are not quite those at the wall itself, as under a face that
    /// leans towards it. That makes the areas approximate.
    pub level: bool,
    /// How far the surface of a wall that is not quite upright moves across the direction, from
    /// one end of its height to where it was looked up: what is narrower than this and the
    /// tolerances may be missed there. 0 for an upright wall and for a face that is no wall.
    pub lean: f64,
    /// Some of it is blocked, and no part is free or unsure.
    pub whole: bool,
    /// The middle of the largest blocked piece.
    pub at: Option<Vec3>,
    /// The faces that block some of it, in order.
    pub blocked_by: Vec<usize>,
    /// The faces near enough to be asked whether they cover it, in order, itself among them where
    /// it may cover itself. Without these it would measure the same.
    pub near: Vec<usize>,
    /// The largest [`Patch::error`] among the face itself and those near enough to be asked
    /// whether they cover it: what is narrower than a few times this may be missed.
    pub error: f64,
}

/// What became of one part.
#[derive(Clone, Debug, PartialEq)]
pub enum Shade {
    /// Its areas.
    Measured(Shaded),
    /// A [`Part::Unread`], or a patch that could not be used.
    Unread,
    /// The limit on the work ran out first.
    NotReached,
}

/// What [`shade`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct Shades {
    /// One entry a part, in the order of the parts.
    pub parts: Vec<Shade>,
    /// The limit on the work was used up.
    pub spent: bool,
}

/// The most cells a side of the grid that finds what may cover a face.
const MOST_CELLS_A_SIDE: usize = 300;

/// No box reaches further than this from the origin, so that products of two coordinates stay
/// finite.
const FARTHEST: f64 = 1e150;

/// Of each face of a scene seen along `up`, the areas that are free and covered.
///
/// A face that faces up or down may be covered by the faces of its own solid that face the
/// other way, by every face of another solid, and by every face that could not be read. A wall
/// is covered the same way upwards and downwards. A patch that can't be used comes out
/// [`Shade::Unread`] and covers as a box around its corners; with no usable bounds, as a box
/// around the whole scene. With an `up` that has no direction, or a tolerance that is not a
/// finite number, every part comes out unread.
///
/// Every patch is read before the first is judged. Parts are then judged in order; when the
/// poll's limit runs out, the one in hand and all after it come out [`Shade::NotReached`].
///
/// # Errors
///
/// Only [`Halt::Stopped`].
pub fn shade(
    parts: &[Part],
    up: Vec3,
    tol: &Tolerances,
    poll: &mut Poll<'_>,
) -> Result<Shades, Halt> {
    let patches = parts.iter().map(|part| match part {
        Part::Pieces(pieces) => pieces.len(),
        Part::Exact(_) | Part::Unread { .. } => 1,
    });
    let patches = patches.fold(0_usize, usize::saturating_add);
    let cells = patches.isqrt().clamp(1, MOST_CELLS_A_SIDE);
    shade_on(parts, up, tol, poll, cells)
}

/// [`shade`] with a grid of `cells` a side.
fn shade_on(
    parts: &[Part],
    up: Vec3,
    tol: &Tolerances,
    poll: &mut Poll<'_>,
    cells: usize,
) -> Result<Shades, Halt> {
    let Some(view) = View::along(up).filter(|view| tol.is_finite() && view.is_finite()) else {
        return Ok(Shades {
            parts: vec![Shade::Unread; parts.len()],
            spent: false,
        });
    };

    // Every patch by itself, so that no face is judged against a shadow that later proves
    // wrong.
    let mut alone: OfParts<Alone<'_>> = Vec::with_capacity(parts.len());
    for part in parts {
        match read_alone(part, &view, tol, poll) {
            Ok(found) => alone.push(found),
            Err(Halt::Stopped) => return Err(Halt::Stopped),
            Err(Halt::Spent) => break,
        }
    }
    let none_judged: Vec<Shade> = parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            let unread = matches!(part, Part::Unread { .. }) || matches!(alone.get(i), Some(None));
            if unread {
                Shade::Unread
            } else {
                Shade::NotReached
            }
        })
        .collect();
    let spent = |parts: Vec<Shade>| Shades { parts, spent: true };
    if alone.len() < parts.len() {
        return Ok(spent(none_judged));
    }

    let scene = Scene::of(parts);
    let boxes: Vec<Option<Patch>> = parts
        .iter()
        .zip(&alone)
        .map(|(part, found)| found.is_none().then(|| scene.boxed(part)))
        .collect();
    let (scene, judged) = match Cover::of(alone, &boxes, view, tol, cells, poll) {
        Ok(ready) => ready,
        Err(Halt::Stopped) => return Err(Halt::Stopped),
        Err(Halt::Spent) => return Ok(spent(none_judged)),
    };

    let mut spent = false;
    let mut shades = Vec::with_capacity(parts.len());
    for part in &judged {
        let Some(part) = part else {
            shades.push(Shade::Unread);
            continue;
        };
        if spent {
            shades.push(Shade::NotReached);
            continue;
        }
        shades.push(match scene.judge(part, poll) {
            Ok(Some(shaded)) => Shade::Measured(shaded),
            Ok(None) => Shade::Unread,
            Err(Halt::Stopped) => return Err(Halt::Stopped),
            Err(Halt::Spent) => {
                spent = true;
                Shade::NotReached
            }
        });
    }
    Ok(Shades {
        parts: shades,
        spent,
    })
}

/// The patches of a part, each read by itself; `None` when the part or one of them can't be used.
fn read_alone<'a>(
    part: &'a Part,
    view: &View,
    tol: &Tolerances,
    poll: &mut Poll<'_>,
) -> Result<Option<Vec<Alone<'a>>>, Halt> {
    let patches = match part {
        Part::Exact(patch) => std::slice::from_ref(patch),
        Part::Pieces(pieces) => pieces.as_slice(),
        Part::Unread { .. } => &[],
    };
    if patches.is_empty() {
        poll.tick(1)?;
        return Ok(None);
    }
    let mut found = Vec::with_capacity(patches.len());
    for patch in patches {
        let Some(one) = Alone::of(patch, view, tol, poll)? else {
            return Ok(None);
        };
        found.push(one);
    }
    Ok(Some(found))
}

/// Of each part its patches as something, in order; `None` for a part that can't be used.
type OfParts<T> = Vec<Option<Vec<T>>>;

/// A patch as it reads without anything over it.
enum Alone<'a> {
    Wall(&'a Patch),
    /// A piece that leans back from the [side](side_of) its face is on: looked at as a wall, but it
    /// may cover others with the region it has on that side.
    Leaning(&'a Patch, Seen),
    /// The regions that face up and down, seen along `up`.
    Faces(&'a Patch, Vec<Seen>),
}

impl<'a> Alone<'a> {
    /// Whether it is a piece of a curved face.
    fn is_piece(&self) -> bool {
        let (Alone::Wall(patch) | Alone::Leaning(patch, _) | Alone::Faces(patch, _)) = self;
        matches!(patch.shape, Shape::Piece { .. })
    }

    /// `None` when it can't be used.
    fn of(
        patch: &'a Patch,
        view: &View,
        tol: &Tolerances,
        poll: &mut Poll<'_>,
    ) -> Result<Option<Alone<'a>>, Halt> {
        poll.tick(steps_to_read(patch))?;
        if matches!(patch.shape, Shape::Box) {
            return Ok(None);
        }
        if is_wall(&patch.shape, view.up, tol.angle) {
            let found = stuck(patch, view, &[], &[], tol, poll)?;
            if !readable(&found) {
                return Ok(None);
            }
            let (Some(side), Shape::Piece { normal, .. }) =
                (side_of(&patch.shape, view.up, tol.angle), patch.shape)
            else {
                return Ok(Some(Alone::Wall(patch)));
            };
            // One whose own plane runs along the view is a line in the picture, and one whose face
            // does covers nothing.
            let leans = normal
                .normalized()
                .is_some_and(|n| n.dot(view.up).abs() > tol.angle);
            if side == 0.0 || !leans {
                return Ok(Some(Alone::Wall(patch)));
            }
            return Ok(match Seen::new(patch, view, side) {
                Ok(Some(seen)) => Some(Alone::Leaning(patch, seen)),
                _ => None,
            });
        }
        let Some(own) = own_view(patch, view) else {
            return Ok(None);
        };
        let mut regions = Vec::new();
        for side in [1.0, -1.0] {
            let (Ok(shared), Ok(turned)) =
                (Seen::new(patch, view, side), Seen::new(patch, &own, side))
            else {
                return Ok(None);
            };
            if let Some(region) = turned
                && !readable(&covered(&region, &[], &own, tol, poll)?)
            {
                return Ok(None);
            }
            regions.extend(shared);
        }
        Ok((!regions.is_empty()).then_some(Alone::Faces(patch, regions)))
    }
}

/// Whether the outline closed and the areas are numbers.
fn readable(found: &Covered) -> bool {
    !found.open
        && [found.total, found.blocked, found.unsure]
            .iter()
            .all(|area| area.is_finite())
}

/// The view a face that is no wall is measured in: across its axis for a cylinder.
fn own_view(patch: &Patch, shared: &View) -> Option<View> {
    match patch.shape {
        Shape::Cylinder { axis, .. } => View::across(shared.up, axis.normalized()?),
        Shape::Plane { .. } | Shape::Piece { .. } | Shape::Box => Some(*shared),
    }
}

/// A region or a box that may cover faces.
struct Blocker<'a> {
    patch: &'a Patch,
    /// Seen along `up`.
    seen: Seen,
}

impl Blocker<'_> {
    fn boxed(&self) -> bool {
        matches!(self.seen.shape, Shape::Box)
    }

    /// Where it lies in the picture, grown by how far off a wall it is looked up.
    fn rect(&self) -> Rect {
        let by = walls::OFF * self.seen.error.max(0.0);
        let Seen { min, max, .. } = self.seen;
        [[min[0] - by, min[1] - by], [max[0] + by, max[1] + by]]
    }
}

/// A patch of a part as it is to be judged.
enum Judged<'a> {
    Wall(&'a Patch),
    /// The places of its regions among the blockers.
    Faces(Range<usize>),
}

/// Everything that may cover a face, and how it is looked at.
struct Cover<'a> {
    blockers: Vec<Blocker<'a>>,
    grid: Grid,
    view: View,
    tol: Tolerances,
}

impl<'a> Cover<'a> {
    /// What may cover anything, on a grid of `cells` a side, and each part as it is to be judged:
    /// `None` for one that `boxes` holds a box for. Where a curved face makes it long, it counts
    /// its steps.
    fn of(
        alone: OfParts<Alone<'a>>,
        boxes: &'a [Option<Patch>],
        view: View,
        tol: &Tolerances,
        cells: usize,
        poll: &mut Poll<'_>,
    ) -> Result<(Cover<'a>, OfParts<Judged<'a>>), Halt> {
        let mut pieces = alone.iter().flatten().flatten();
        let step = u32::from(pieces.any(Alone::is_piece));
        let mut blockers: Vec<Blocker<'a>> = Vec::new();
        let mut judged = Vec::with_capacity(alone.len());
        for (found, boxed) in alone.into_iter().zip(boxes) {
            // A box that is a line in the picture casts no shadow.
            if let Some(patch) = boxed
                && let Ok(Some(seen)) = Seen::new(patch, &view, 1.0)
            {
                blockers.push(Blocker { patch, seen });
            }
            let Some(patches) = found else {
                judged.push(None);
                continue;
            };
            let mut placed = Vec::with_capacity(patches.len());
            for one in patches {
                poll.tick(step)?;
                placed.push(match one {
                    Alone::Wall(wall) => Judged::Wall(wall),
                    Alone::Leaning(patch, seen) => {
                        blockers.push(Blocker { patch, seen });
                        Judged::Wall(patch)
                    }
                    Alone::Faces(patch, regions) => {
                        let from = blockers.len();
                        blockers.extend(regions.into_iter().map(|seen| Blocker { patch, seen }));
                        Judged::Faces(from..blockers.len())
                    }
                });
            }
            judged.push(Some(placed));
        }
        let rects = blockers.iter().map(Blocker::rect).collect();
        let cover = Cover {
            grid: Grid::new(rects, cells, step, poll)?,
            blockers,
            view,
            tol: *tol,
        };
        Ok((cover, judged))
    }

    /// The areas of a part, of all its patches together. `None` when one of them turns out not
    /// to be usable.
    fn judge(&self, part: &[Judged<'_>], poll: &mut Poll<'_>) -> Result<Option<Shaded>, Halt> {
        let mut sum = Sum::default();
        for patch in part {
            poll.tick(1)?;
            let read = match patch {
                Judged::Wall(wall) => self.wall(wall, &mut sum, poll)?,
                Judged::Faces(own) => self.faces(own.clone(), &mut sum, poll)?,
            };
            if !read {
                return Ok(None);
            }
        }
        Ok(Some(sum.shaded()))
    }

    /// The blockers whose rectangle meets `rect`, in the order of the parts.
    fn near(&self, rect: &Rect, poll: &mut Poll<'_>) -> Result<Vec<&Blocker<'_>>, Halt> {
        let found = self.grid.near(rect, poll)?;
        Ok(found
            .into_iter()
            .filter_map(|i| self.blockers.get(i))
            .collect())
    }

    /// Adds a wall to `sum`; `false` when it can't be used.
    fn wall(&self, wall: &Patch, sum: &mut Sum, poll: &mut Poll<'_>) -> Result<bool, Halt> {
        let Some([min, max]) = footprint(wall, &self.view, &self.tol) else {
            return Ok(false);
        };
        // A blocker is looked up by the wall's own error where that is the larger.
        let by = walls::OFF * wall.error.max(0.0);
        let rect = [[min[0] - by, min[1] - by], [max[0] + by, max[1] + by]];
        let near = self.near(&rect, poll)?;
        // Of its own solid what faces the other way; of another and of boxes, everything.
        let over = |side: f64| -> Vec<&Seen> {
            near.iter()
                .filter(|b| b.boxed() || b.seen.solid != wall.solid || b.seen.side == side)
                .map(|b| &b.seen)
                .collect()
        };
        sum.rough(wall.error, &near);
        // A piece may stand on edge, or lean back, where the face itself looks up or down: only
        // what lies on that side covers it.
        let Some(side) = side_of(&wall.shape, self.view.up, self.tol.angle) else {
            return Ok(false);
        };
        if side == 0.0 {
            let found = stuck(wall, &self.view, &over(-1.0), &over(1.0), &self.tol, poll)?;
            if !readable(&found) {
                return Ok(false);
            }
            sum.edge_on += sum.add(found);
            return Ok(true);
        }
        let Some(found) = self.one_way(wall, side, &over(-side), &rect, poll)? else {
            return Ok(false);
        };
        let free = sum.add(found);
        *(if side > 0.0 {
            &mut sum.up
        } else {
            &mut sum.down
        }) += free;
        Ok(true)
    }

    /// What `ahead` covers of a wall on the way to `side`, 1.0 or -1.0, whatever lies the other
    /// way. `rect` holds the place in the picture that it is looked up from. `None` when it can't
    /// be used.
    fn one_way(
        &self,
        wall: &Patch,
        side: f64,
        ahead: &[&Seen],
        rect: &Rect,
        poll: &mut Poll<'_>,
    ) -> Result<Option<Covered>, Halt> {
        // With all of it covered from behind, what is stuck is what is covered ahead.
        let View { up, x, y } = self.view;
        let heights = wall.rings.iter().flatten().map(|p| p.dot(up) * side);
        let height = (heights.fold(f64::INFINITY, f64::min) - 1.0) * side;
        let [low, high] = *rect;
        let at = |a: f64, b: f64| x * a + y * b + up * height;
        let ring = vec![
            at(low[0] - 1.0, low[1] - 1.0),
            at(high[0] + 1.0, low[1] - 1.0),
            at(high[0] + 1.0, high[1] + 1.0),
            at(low[0] - 1.0, high[1] + 1.0),
        ];
        let behind = Patch {
            face: usize::MAX,
            shape: Shape::Plane {
                normal: up * side,
                on: at(low[0], low[1]),
            },
            rings: vec![ring],
            ..wall.clone()
        };
        let Ok(Some(behind)) = Seen::new(&behind, &self.view, side) else {
            return Ok(None);
        };
        let behind = [&behind];
        let (above, below) = if side > 0.0 {
            (ahead, behind.as_slice())
        } else {
            (behind.as_slice(), ahead)
        };
        let mut found = stuck(wall, &self.view, above, below, &self.tol, poll)?;
        // It is no face of the scene.
        found.by.remove(&usize::MAX);
        Ok(readable(&found).then_some(found))
    }

    /// Adds the regions of a patch to `sum`; `false` when one can't be used.
    fn faces(&self, own: Range<usize>, sum: &mut Sum, poll: &mut Poll<'_>) -> Result<bool, Halt> {
        for region in self.blockers.get(own).into_iter().flatten() {
            let side = region.seen.side;
            let near = self.near(&[region.seen.min, region.seen.max], poll)?;
            let may = |b: &&Blocker<'_>| {
                b.boxed() || b.seen.solid != region.seen.solid || b.seen.side != side
            };
            let mut near: Vec<&Blocker<'_>> = near.into_iter().filter(may).collect();
            // Also what is left out next: it may lie its own error further.
            sum.rough(region.seen.error, &near);
            near.retain(|b| {
                let height = self.tol.height_of(&region.seen, &b.seen);
                if side > 0.0 {
                    b.seen.high > region.seen.low + height
                } else {
                    b.seen.low < region.seen.high - height
                }
            });

            let found = if matches!(region.seen.shape, Shape::Cylinder { .. }) {
                // Seen again across the axis, with what may cover it.
                let Some(view) = own_view(region.patch, &self.view) else {
                    return Ok(false);
                };
                let Ok(Some(turned)) = Seen::new(region.patch, &view, side) else {
                    return Ok(false);
                };
                let mut blockers = Vec::new();
                for b in near {
                    let edges = u32::try_from(b.seen.edges.len()).unwrap_or(u32::MAX);
                    poll.tick(edges)?;
                    match Seen::new(b.patch, &view, b.seen.side) {
                        Ok(Some(seen)) => blockers.push(seen),
                        // No outline on that side in this view: it casts no shadow here.
                        Ok(None) => {}
                        // It may cover the face, and where is not known.
                        Err(_) => return Ok(false),
                    }
                }
                let blockers: Vec<&Seen> = blockers.iter().collect();
                covered(&turned, &blockers, &view, &self.tol, poll)?
            } else {
                let blockers: Vec<&Seen> = near.iter().map(|b| &b.seen).collect();
                covered(&region.seen, &blockers, &self.view, &self.tol, poll)?
            };
            if !readable(&found) {
                return Ok(false);
            }
            let free = sum.add(found);
            if side > 0.0 {
                sum.up += free;
            } else {
                sum.down += free;
            }
        }
        Ok(true)
    }
}

/// The areas of one part, from its patches and their sides.
#[derive(Default)]
struct Sum {
    total: f64,
    up: f64,
    down: f64,
    edge_on: f64,
    blocked: f64,
    unsure: f64,
    sloped: bool,
    lean: f64,
    widest: Option<(f64, Vec3)>,
    by: BTreeSet<usize>,
    near: BTreeSet<usize>,
    error: f64,
}

impl Sum {
    /// Takes in what may cover a patch, and how far off its outline and theirs are.
    fn rough(&mut self, own: f64, near: &[&Blocker<'_>]) {
        let errors = near.iter().map(|b| b.seen.error);
        self.error = errors.fold(self.error.max(own), f64::max);
        // Those of one face come one after the other.
        let runs = near.chunk_by(|a, b| a.seen.face == b.seen.face);
        self.near
            .extend(runs.filter_map(|run| run.first()).map(|b| b.seen.face));
    }

    /// Adds what covers one side of a face, or a wall, and returns the free area of it.
    fn add(&mut self, found: Covered) -> f64 {
        self.total += found.total;
        self.blocked += found.blocked;
        self.unsure += found.unsure;
        self.sloped |= found.sloped;
        self.lean = self.lean.max(found.lean);
        self.by.extend(found.by);
        if let Some(piece) = found.widest
            && self.widest.is_none_or(|(widest, _)| piece.0 > widest)
        {
            self.widest = Some(piece);
        }
        (found.total - found.blocked - found.unsure).max(0.0)
    }

    fn shaded(self) -> Shaded {
        let free = self.up + self.down + self.edge_on;
        Shaded {
            up: self.up,
            down: self.down,
            edge_on: self.edge_on,
            blocked: self.blocked,
            unsure: self.unsure,
            level: !self.sloped,
            lean: self.lean,
            whole: self.blocked > 0.0 && free + self.unsure <= 1e-9 * self.total,
            at: self.widest.map(|(_, at)| at),
            blocked_by: self.by.into_iter().collect(),
            near: self.near.into_iter().collect(),
            error: self.error,
        }
    }
}

/// The bounds of everything in a scene whose bounds are known, and how far off a wall a
/// blocker may be looked up.
struct Scene {
    low: [f64; 3],
    high: [f64; 3],
    error: f64,
}

impl Scene {
    fn of(parts: &[Part]) -> Scene {
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        let mut error: f64 = 0.0;
        for part in parts {
            let patches = match part {
                Part::Exact(patch) => std::slice::from_ref(patch),
                Part::Pieces(pieces) => pieces.as_slice(),
                Part::Unread { .. } => &[],
            };
            let errors = patches.iter().map(|patch| patch.error);
            error = errors.filter(|e| e.is_finite()).fold(error, f64::max);
            if let Some([from, to]) = bounds(part) {
                for ((low, high), (from, to)) in
                    low.iter_mut().zip(&mut high).zip(from.iter().zip(to))
                {
                    *low = low.min(*from);
                    *high = high.max(to);
                }
            }
        }
        // Nothing has known bounds: nothing is there to cover.
        if low.iter().zip(&high).any(|(low, high)| low > high) {
            (low, high) = ([0.0; 3], [0.0; 3]);
        }
        Scene { low, high, error }
    }

    /// The box that stands for a part that is not measured: around its bounds, or where those
    /// are not known, around the whole scene with room to spare on every side.
    fn boxed(&self, part: &Part) -> Patch {
        let (face, solid) = match part {
            Part::Exact(patch) => (patch.face, patch.solid),
            // Without a piece its solid isn't known: one of its own, which covers everything.
            Part::Pieces(pieces) => pieces
                .first()
                .map_or((usize::MAX, usize::MAX), |patch| (patch.face, patch.solid)),
            &Part::Unread { face, solid, .. } => (face, solid),
        };
        let [low, high] = bounds(part).unwrap_or_else(|| {
            let reach = self.low.iter().zip(&self.high).map(|(l, h)| h - l);
            let spare = reach.fold(0.0, f64::max) + 4.0 * self.error + 1.0;
            [self.low.map(|l| l - spare), self.high.map(|h| h + spare)]
        });
        let [x0, y0, z0] = low.map(|c| c.clamp(-FARTHEST, FARTHEST));
        let [x1, y1, z1] = high.map(|c| c.clamp(-FARTHEST, FARTHEST));
        let corners = [z0, z1].into_iter().flat_map(|z| {
            [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Vec3::new(x, y, z))
        });
        Patch {
            face,
            solid,
            shape: Shape::Box,
            rings: vec![corners.collect()],
            error: 0.0,
        }
    }
}

/// The least and the greatest coordinates of a part; `None` where they are not known.
fn bounds(part: &Part) -> Option<[[f64; 3]; 2]> {
    let pieces = match part {
        &Part::Unread { low, high, .. } => {
            let known = finite(low)
                && finite(high)
                && low.x <= high.x
                && low.y <= high.y
                && low.z <= high.z;
            return known.then_some([[low.x, low.y, low.z], [high.x, high.y, high.z]]);
        }
        Part::Exact(patch) => return patch_bounds(patch),
        Part::Pieces(pieces) => pieces,
    };
    let mut all = pieces.iter().map(patch_bounds);
    let first = all.next()??;
    all.try_fold(first, |[low, high], next| {
        let [from, to] = next?;
        let ([x0, y0, z0], [x1, y1, z1]) = (from, to);
        Some([
            [low[0].min(x0), low[1].min(y0), low[2].min(z0)],
            [high[0].max(x1), high[1].max(y1), high[2].max(z1)],
        ])
    })
}

/// [`bounds`] of one patch.
fn patch_bounds(patch: &Patch) -> Option<[[f64; 3]; 2]> {
    // A loop of fewer than two corners is an outline that was not read.
    if patch.rings.is_empty() || patch.rings.iter().any(|ring| ring.len() < 2) {
        return None;
    }
    // A round face can bulge past its corners: with its corners on one side only, as far as
    // twice its radius.
    let grow = match patch.shape {
        Shape::Cylinder { radius, .. } => 2.0 * radius.abs(),
        Shape::Plane { .. } | Shape::Piece { .. } | Shape::Box => 0.0,
    };
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for &p in patch.rings.iter().flatten() {
        if !(finite(p) && grow.is_finite()) {
            return None;
        }
        for ((low, high), c) in low.iter_mut().zip(&mut high).zip([p.x, p.y, p.z]) {
            *low = low.min(c - grow);
            *high = high.max(c + grow);
        }
    }
    Some([low, high])
}

/// The own area of a plane, a cylinder or a piece inside its outline, whatever the direction it
/// is seen from; holes count off. `Ok(None)` when the patch can't be used or holds no area.
///
/// # Errors
///
/// [`Halt`] when the poll says so.
pub fn outline_area(patch: &Patch, poll: &mut Poll<'_>) -> Result<Option<f64>, Halt> {
    poll.tick(steps_to_read(patch))?;
    // The side a piece faces says nothing here: it is measured as the plane it lies in.
    let plane = match (patch.shape, patch.rings.iter().flatten().next()) {
        (Shape::Piece { normal, .. }, Some(&on)) => Some(Patch {
            shape: Shape::Plane { normal, on },
            ..patch.clone()
        }),
        _ => None,
    };
    let patch = plane.as_ref().unwrap_or(patch);
    let along = match patch.shape {
        Shape::Plane { normal, .. } => normal,
        Shape::Cylinder { axis, .. } => axis,
        Shape::Piece { .. } | Shape::Box => return Ok(None),
    };
    let Some(view) = View::along(along) else {
        return Ok(None);
    };
    // Nothing is over it, so only the angle of a cylinder's axis to itself matters.
    let tol = Tolerances {
        angle: EPS,
        height: 0.0,
        piece_height: 0.0,
        overlap: 0.0,
        steps: 1,
    };
    let found = if matches!(patch.shape, Shape::Plane { .. }) {
        let Ok(Some(region)) = Seen::new(patch, &view, 1.0) else {
            return Ok(None);
        };
        covered(&region, &[], &view, &tol, poll)?
    } else {
        stuck(patch, &view, &[], &[], &tol, poll)?
    };
    Ok((readable(&found) && found.total > 0.0).then_some(found.total))
}

/// One step for a patch, and one for each corner read.
fn steps_to_read(patch: &Patch) -> u32 {
    let corners: usize = patch.rings.iter().map(Vec::len).sum();
    u32::try_from(corners).map_or(u32::MAX, |n| n.saturating_add(1))
}

/// How far the corners of a plane's or cylinder's outline lie off its surface: the least and
/// the greatest, positive out of the material. [`outline_area`] can't tell an outline that lies
/// beside its surface. `None` when there is no corner, or a number that can't be used, and for a
/// piece, whose corners are all there is of its surface.
#[must_use]
pub fn outline_offset(patch: &Patch) -> Option<[f64; 2]> {
    if !patch.is_finite() {
        return None;
    }
    let corners = patch.rings.iter().flatten();
    let reach = |off: &dyn Fn(Vec3) -> f64| {
        corners.fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], &p| {
            let off = off(p);
            [low.min(off), high.max(off)]
        })
    };
    let [low, high] = match patch.shape {
        Shape::Plane { normal, on } => {
            let out = normal.normalized()?;
            reach(&|p| (p - on).dot(out))
        }
        Shape::Cylinder {
            origin,
            axis,
            radius,
            outward,
        } => {
            axis.normalized()?;
            reach(&|p| (line_point_distance(origin, axis, p) - radius) * outward)
        }
        Shape::Piece { .. } | Shape::Box => return None,
    };
    (low <= high).then_some([low, high])
}

/// Whether a cylinder's surface faces away from its axis (a boss) at `point`, where its normal
/// out of the material is `normal`. `None` where that can't be told: the axis has no direction,
/// the point lies on it, or the normal runs along the surface.
#[must_use]
pub fn faces_away(origin: Vec3, axis: Vec3, point: Vec3, normal: Vec3) -> Option<bool> {
    let axis = axis.normalized()?;
    let from = point - origin;
    let out = (from - axis * from.dot(axis)).normalized()?;
    let side = out.dot(normal.normalized()?);
    (side.abs() > EPS).then_some(side > 0.0)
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
pub struct Tolerances {
    /// The angle, in radians, within which a face runs along the view.
    pub angle: f64,
    /// How much further a face must lie to cover another.
    pub height: f64,
    /// The same where one of the two is a [`Shape::Piece`]: it lies a little beside the curved
    /// face it stands for.
    pub piece_height: f64,
    /// How wide an overlap must be to count.
    pub overlap: f64,
    /// The parts a stretch of wall is divided into where a height over it is no straight line.
    pub steps: usize,
}

impl Tolerances {
    fn is_finite(&self) -> bool {
        [self.angle, self.height, self.piece_height, self.overlap]
            .iter()
            .all(|t| t.is_finite())
    }

    /// How much further one of these must lie to cover the other.
    fn height_of(&self, a: &Seen, b: &Seen) -> f64 {
        self.height_if(a.piece || b.piece)
    }

    /// The height for a pair with or without a piece among them.
    fn height_if(&self, piece: bool) -> f64 {
        if piece {
            self.piece_height
        } else {
            self.height
        }
    }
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

    /// Counts `n` steps, but no more than the limit leaves. It asks whether to stop on the first
    /// call, then every 4,096 steps.
    ///
    /// # Errors
    ///
    /// [`Halt::Stopped`] when asked to stop, [`Halt::Spent`] past the limit.
    pub fn tick(&mut self, n: u32) -> Result<(), Halt> {
        let asked = u64::from(n);
        let counted = self.left.map_or(asked, |left| left.min(asked));
        self.used = self.used.saturating_add(counted);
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

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use cad_values::Vec3;

    use super::grid::Grid;
    use super::seen::Seen;
    use super::strips::tests::{SAG, arc, cylinder, flat, near, rect, tolerances, v};
    use super::walls::tests::{circle, read, shelf, upright_wall, wall};
    use super::{
        Blocker, Cover, Halt, Judged, Part, Patch, Poll, Shade, Shaded, Shades, Shape, Tolerances,
        View, faces_away, outline_area, outline_offset, read_alone, shade, shade_on,
    };
    use crate::det;
    use crate::vec_geom::Vec3Geom as _;

    fn z() -> Vec3 {
        v(0.0, 0.0, 1.0)
    }

    fn exact(face: usize, patch: Patch) -> Part {
        Part::Exact(read(Patch { face, ..patch }))
    }

    /// The patches as parts, numbered in order.
    fn numbered(patches: impl IntoIterator<Item = Patch>) -> Vec<Part> {
        patches
            .into_iter()
            .enumerate()
            .map(|(i, p)| exact(i, p))
            .collect()
    }

    fn unread(face: usize, solid: usize, low: Vec3, high: Vec3) -> Part {
        Part::Unread {
            face,
            solid,
            low,
            high,
        }
    }

    fn run(parts: &[Part], up: Vec3) -> Shades {
        let stopped = || false;
        let mut poll = Poll::new(&stopped, None);
        shade(parts, up, &tolerances(), &mut poll).unwrap()
    }

    fn measured(shades: &Shades, i: usize) -> &Shaded {
        match &shades.parts[i] {
            Shade::Measured(shaded) => shaded,
            other => panic!("part {i} is {other:?}"),
        }
    }

    /// The five areas of one part against hand values, in the order up, down, edge on,
    /// blocked, unsure.
    fn areas(shades: &Shades, i: usize, want: [f64; 5], within: f64) {
        let got = measured(shades, i);
        let got = [got.up, got.down, got.edge_on, got.blocked, got.unsure];
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() <= within, "part {i}: {got:?}, not {want:?}");
        }
    }

    /// Up, down, edge on, blocked and unsure over all the parts that were measured.
    fn totals(shades: &Shades) -> [f64; 5] {
        let mut sum = [0.0; 5];
        for part in &shades.parts {
            if let Shade::Measured(s) = part {
                for (total, area) in sum
                    .iter_mut()
                    .zip([s.up, s.down, s.edge_on, s.blocked, s.unsure])
                {
                    *total += area;
                }
            }
        }
        sum
    }

    /// The six faces of a box of one solid: top, bottom, -x, +x, -y, +y.
    fn cuboid(solid: usize, low: [f64; 3], high: [f64; 3]) -> [Patch; 6] {
        let [x0, y0, z0] = low;
        let [x1, y1, z1] = high;
        let across_x = |x: f64, out: f64| {
            let corners = [v(x, y0, z0), v(x, y1, z0), v(x, y1, z1), v(x, y0, z1)];
            flat(v(out, 0.0, 0.0), &corners)
        };
        let across_y = |y: f64, out: f64| {
            let corners = [v(x0, y, z0), v(x1, y, z0), v(x1, y, z1), v(x0, y, z1)];
            flat(v(0.0, out, 0.0), &corners)
        };
        [
            rect(z1, x0, x1, y0, y1, true),
            rect(z0, x0, x1, y0, y1, false),
            across_x(x0, -1.0),
            across_x(x1, 1.0),
            across_y(y0, -1.0),
            across_y(y1, 1.0),
        ]
        .map(|p| Patch { solid, ..p })
    }

    fn block() -> Vec<Part> {
        numbered(cuboid(0, [0.0, 0.0, 0.0], [10.0, 20.0, 30.0]))
    }

    /// The wall x = 10, a roof over it and a floor under it that reaches 10 further than
    /// the roof.
    fn roofed() -> [Patch; 3] {
        [
            upright_wall(0.0, 30.0, 10.0, 20.0),
            shelf(1, 20.0, 0.0, 30.0, false),
            rect(10.0, 10.0, 50.0, 0.0, 30.0, true),
        ]
    }

    #[test]
    fn a_box_is_free_on_every_side() {
        let got = run(&block(), z());
        // 10 × 20 above and below; 2 × 10 × 30 + 2 × 20 × 30 = 1800 along the direction.
        let want = [200.0, 200.0, 1800.0, 0.0, 0.0];
        for (g, w) in totals(&got).iter().zip(want) {
            near(*g, w, 1e-9);
        }
        for i in 0..6 {
            let part = measured(&got, i);
            assert!(part.level && !part.whole && part.at.is_none() && part.blocked_by.is_empty());
        }
        assert!(!got.spent);
    }

    #[test]
    fn turning_the_direction_round_swaps_the_sides() {
        let parts = numbered(roofed());
        let down = run(&parts, z());
        let turned = run(&parts, v(0.0, 0.0, -1.0));
        // The wall 30 × 10 is stuck. The roof 30 × 30 lies wholly over the floor. The floor
        // 40 × 30 has 30 × 30 under the roof and 10 × 30 free.
        areas(&down, 0, [0.0, 0.0, 0.0, 300.0, 0.0], 1e-9);
        areas(&down, 1, [0.0, 0.0, 0.0, 900.0, 0.0], 1e-9);
        areas(&down, 2, [300.0, 0.0, 0.0, 900.0, 0.0], 1e-9);
        areas(&turned, 2, [0.0, 300.0, 0.0, 900.0, 0.0], 1e-9);
        let [up_a, down_a, _, blocked_a, _] = totals(&down);
        let [up_b, down_b, _, blocked_b, _] = totals(&turned);
        near(up_a, down_b, 1e-9);
        near(down_a, up_b, 1e-9);
        near(blocked_a, blocked_b, 1e-9);
        near(blocked_a, 2100.0, 1e-9);

        let wall = measured(&down, 0);
        assert!(wall.whole && wall.level);
        assert_eq!(wall.blocked_by, [1, 2]);
        assert!(wall.at.unwrap().dist(v(10.0, 15.0, 15.0)) < 1e-9);
        assert!(measured(&down, 1).whole && !measured(&down, 2).whole);
    }

    #[test]
    fn an_unread_blocker_leaves_the_face_below_unchecked() {
        let parts = [
            exact(0, rect(10.0, 0.0, 30.0, 0.0, 30.0, true)),
            unread(1, 0, v(0.0, 0.0, 20.0), v(20.0, 30.0, 25.0)),
        ];
        let got = run(&parts, z());
        // 30 × 30, of it 20 × 30 under the box.
        areas(&got, 0, [300.0, 0.0, 0.0, 0.0, 600.0], 1e-9);
        assert_eq!(got.parts[1], Shade::Unread);
        assert!(measured(&got, 0).blocked_by.is_empty() && !measured(&got, 0).whole);
    }

    #[test]
    fn an_unread_part_leaves_walls_unchecked_too() {
        for solid in [0, 1] {
            let parts = [
                exact(0, upright_wall(0.0, 30.0, 10.0, 20.0)),
                exact(1, shelf(1, 10.0, 0.0, 30.0, true)),
                unread(2, solid, v(10.0, 0.0, 15.0), v(40.0, 30.0, 25.0)),
            ];
            let got = run(&parts, z());
            // 30 × 10, all of it under the box and over the floor or the box.
            areas(&got, 0, [0.0, 0.0, 0.0, 0.0, 300.0], 1e-9);
        }
    }

    #[test]
    fn two_boxes_pressed_together_are_stuck_between() {
        let first = cuboid(0, [0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
        let second = cuboid(1, [10.0, 0.0, 0.0], [20.0, 10.0, 10.0]);
        let parts = numbered(first.into_iter().chain(second));
        let got = run(&parts, z());
        // Two tops and two bottoms of 10 × 10; six free walls and two pressed ones.
        let want = [200.0, 200.0, 600.0, 200.0, 0.0];
        for (g, w) in totals(&got).iter().zip(want) {
            near(*g, w, 1e-9);
        }
        // +x of the first is part 3, -x of the second part 8.
        for i in [3, 8] {
            assert!(measured(&got, i).whole, "part {i}");
        }
        assert_eq!((0..12).filter(|&i| measured(&got, i).whole).count(), 2);
    }

    /// The area inside an outline, with nothing to stop it.
    fn area(patch: &Patch) -> Option<f64> {
        let stopped = || false;
        outline_area(patch, &mut Poll::new(&stopped, None)).unwrap()
    }

    #[test]
    fn outline_area_knows_planes_and_cylinders() {
        // 10 × 10 on a plane 60° from level.
        let (cos, sin) = (0.5, 3f64.sqrt() / 2.0);
        let slope = read(flat(
            v(0.0, -sin, cos),
            &[
                v(0.0, 0.0, 0.0),
                v(10.0, 0.0, 0.0),
                v(10.0, 10.0 * cos, 10.0 * sin),
                v(0.0, 10.0 * cos, 10.0 * sin),
            ],
        ));
        near(area(&slope).unwrap(), 100.0, 1e-9);

        // One loop: round the floor, up the seam, back round the top and down again.
        let mut ring = circle(12.0, 0.0, SAG);
        ring.extend(circle(12.0, 30.0, SAG).into_iter().rev());
        let hole = cylinder(v(0.0, 0.0, 0.0), z(), 12.0, -1.0, vec![ring]);
        // 2π × 12 × 30.
        near(area(&hole).unwrap(), 2261.947, 0.01);
        // A lying one, seen along its own axis: 2π × 10 × 30.
        near(area(&lying(-1.0)).unwrap(), 1884.956, 0.01);

        // A window counts off: 10 × 10 - 2 × 2.
        let mut windowed = read(rect(0.0, 0.0, 10.0, 0.0, 10.0, true));
        windowed
            .rings
            .push(rect(0.0, 4.0, 6.0, 4.0, 6.0, true).rings[0].clone());
        near(area(&windowed).unwrap(), 96.0, 1e-9);

        let boxed = Patch {
            shape: Shape::Box,
            ..windowed.clone()
        };
        assert_eq!(area(&boxed), None);
        let bare = Patch {
            rings: Vec::new(),
            ..windowed.clone()
        };
        assert_eq!(area(&bare), None);
        let line = wall(&[(0.0, 1.0), (30.0, 1.0)]);
        assert_eq!(area(&line), None);
    }

    #[test]
    fn an_outline_area_counts_its_steps_and_can_be_stopped() {
        // One for the patch and one for each of its 4 corners. Then its 4 edges, their 8 ends in
        // order, the 4 edges again as they are set out for the strips, and one strip with the 2
        // edges across it.
        let steps = 5 + 4 + 8 + 4 + (1 + 2);
        let square = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let (running, stopped) = (|| false, || true);
        let mut poll = Poll::new(&running, Some(steps));
        assert!(outline_area(&square, &mut poll).unwrap().is_some());
        assert_eq!(poll.used(), steps);
        let halted = |poll: &mut Poll<'_>| outline_area(&square, poll).unwrap_err();
        assert_eq!(
            halted(&mut Poll::new(&running, Some(steps - 1))),
            Halt::Spent
        );
        assert_eq!(halted(&mut Poll::new(&stopped, None)), Halt::Stopped);
    }

    #[test]
    fn an_outline_beside_its_surface_is_told() {
        // The wall x = 10, facing +x, its corners from 0.3 inside the plane to 0.1 outside.
        let bowed = flat(
            v(2.0, 0.0, 0.0),
            &[v(10.0, 0.0, 0.0), v(9.7, 5.0, 0.0), v(10.1, 5.0, 8.0)],
        );
        let on = |on: Vec3| Patch {
            shape: Shape::Plane {
                normal: v(2.0, 0.0, 0.0),
                on,
            },
            ..bowed.clone()
        };
        let [low, high] = outline_offset(&on(v(10.0, 50.0, -7.0))).unwrap();
        near(low, -0.3, 1e-12);
        near(high, 0.1, 1e-12);
        // All of it 0.05 inside a plane at x = 10.15.
        let [low, high] = outline_offset(&on(v(10.15, 0.0, 0.0))).unwrap();
        near(low, -0.45, 1e-12);
        near(high, -0.05, 1e-12);

        // A surface of radius 13 outlined at 12: 1 inside a boss, 1 out into a hole. The axis
        // is named by any point of it.
        for (outward, want) in [(1.0, -1.0), (-1.0, 1.0)] {
            let rings = vec![circle(12.0, 0.0, SAG), circle(12.0, 30.0, SAG)];
            let round = cylinder(v(0.0, 0.0, 77.0), v(0.0, 0.0, -3.0), 13.0, outward, rings);
            let [low, high] = outline_offset(&round).unwrap();
            near(low, want, 1e-9);
            near(high, want, 1e-9);
        }

        let with = |shape: Shape| {
            outline_offset(&Patch {
                shape,
                ..bowed.clone()
            })
        };
        assert_eq!(with(Shape::Box), None);
        assert_eq!(
            with(Shape::Plane {
                normal: v(0.0, 0.0, 0.0),
                on: z(),
            }),
            None
        );
        assert_eq!(outline_offset(&on(v(f64::NAN, 0.0, 0.0))), None);
        let bare = Patch {
            rings: vec![Vec::new()],
            ..bowed.clone()
        };
        assert_eq!(outline_offset(&bare), None);
    }

    /// A steep plane whose first corner lies a little out of it is as high as the plane is.
    #[test]
    fn a_corner_off_a_steep_plane_does_not_lift_it() {
        let (sin, cos) = (0.001, det::sqrt(1.0 - 1e-6));
        let (out, along) = (v(0.0, -cos, sin), v(0.0, sin, cos));
        let at = |x: f64, t: f64, off: f64| v(x, 0.0, 0.0) + along * t + out * off;
        let mut plane = flat(
            out,
            &[
                at(0.0, 0.0, 0.0),
                at(10.0, 0.0, 0.0),
                at(10.0, 10.0, 0.0),
                at(0.0, 10.0, 0.0),
            ],
        );
        // `on` stays the corner that lies in the plane.
        plane.rings[0][0] = at(0.0, 0.0, 0.0019);
        // 0.0015 along the normal is 1.5 along the view.
        let lid = flat(
            out * -1.0,
            &[
                at(-5.0, -5.0, 0.0015),
                at(15.0, -5.0, 0.0015),
                at(15.0, 15.0, 0.0015),
                at(-5.0, 15.0, 0.0015),
            ],
        );
        let got = run(&numbered([plane, lid]), z());
        let got = measured(&got, 0);
        // The 10 × 10, and what the corner adds to the outline as seen: ½ × 10 × 0.0019 / 0.001.
        near(got.blocked, 109.5, 1e-3);
        near(got.up, 0.0, 0.0);
    }

    #[test]
    fn a_limit_keeps_whole_faces_only() {
        // The box; then a scene with an unread part and faces that shade each other.
        let mut shaded = numbered(roofed());
        shaded.push(unread(3, 0, v(10.0, 0.0, 30.0), v(20.0, 30.0, 31.0)));
        for parts in [block(), shaded] {
            let stopped = || false;
            let mut poll = Poll::new(&stopped, None);
            let full = shade(&parts, z(), &tolerances(), &mut poll).unwrap();
            let used = poll.used();
            assert!(!full.spent && used > 0);
            let mut kept = 0;
            for limit in 0..=used {
                let mut poll = Poll::new(&stopped, Some(limit));
                let got = shade(&parts, z(), &tolerances(), &mut poll).unwrap();
                assert_eq!(got.spent, limit < used, "limit {limit} of {used}");
                assert_eq!(poll.used(), limit, "no more steps than allowed");
                assert_eq!(got.parts.len(), parts.len());
                for ((got, full), part) in got.parts.iter().zip(&full.parts).zip(&parts) {
                    if matches!(part, Part::Unread { .. }) {
                        assert_eq!(*got, Shade::Unread);
                    } else {
                        assert!(got == full || *got == Shade::NotReached, "limit {limit}");
                    }
                }
                let now = got
                    .parts
                    .iter()
                    .filter(|p| matches!(p, Shade::Measured(_)))
                    .count();
                // More work never measures less.
                assert!(now >= kept);
                kept = now;
            }
        }
    }

    #[test]
    fn a_boss_faces_away_and_a_hole_does_not() {
        let o = v(0.0, 0.0, 0.0);
        let point = v(5.0, 0.0, 3.0);
        assert_eq!(faces_away(o, z(), point, v(1.0, 0.0, 0.0)), Some(true));
        assert_eq!(faces_away(o, z(), point, v(-1.0, 0.0, 0.0)), Some(false));
        assert_eq!(faces_away(o, z(), v(0.0, 0.0, 3.0), v(1.0, 0.0, 0.0)), None);
        assert_eq!(
            faces_away(o, v(0.0, 0.0, 0.0), point, v(1.0, 0.0, 0.0)),
            None
        );
        assert_eq!(faces_away(o, z(), point, v(f64::NAN, 0.0, 0.0)), None);
        assert_eq!(faces_away(o, z(), point, v(0.0, 1.0, 0.0)), None);
    }

    /// A floor under a face that can't be used, and a face over both.
    fn around_a_bad_one(bad: Patch) -> Shades {
        let parts = [
            exact(0, rect(0.0, 0.0, 30.0, 0.0, 30.0, true)),
            exact(1, bad),
            exact(2, rect(20.0, 0.0, 30.0, 0.0, 30.0, true)),
        ];
        run(&parts, z())
    }

    #[test]
    fn an_unusable_patch_leaves_its_neighbours_unsure() {
        let good = rect(10.0, 0.0, 20.0, 0.0, 30.0, false);
        let no_normal = Patch {
            shape: Shape::Plane {
                normal: v(0.0, 0.0, 0.0),
                on: v(0.0, 0.0, 10.0),
            },
            ..good.clone()
        };
        let boxed = Patch {
            shape: Shape::Box,
            ..good.clone()
        };
        for bad in [no_normal, boxed] {
            let got = around_a_bad_one(bad);
            // 20 × 30 of the floor, which comes before it, lies under its corners.
            areas(&got, 0, [300.0, 0.0, 0.0, 0.0, 600.0], 1e-9);
            assert_eq!(got.parts[1], Shade::Unread);
            // Nothing of it is over the upper face.
            areas(&got, 2, [900.0, 0.0, 0.0, 0.0, 0.0], 1e-9);
        }
    }

    #[test]
    fn a_patch_with_no_known_bounds_may_be_anywhere() {
        let good = rect(10.0, 0.0, 20.0, 0.0, 30.0, false);
        let mut not_finite = good.clone();
        not_finite.rings[0][2].x = f64::NAN;
        let mut endless = good.clone();
        endless.rings[0][2].z = f64::INFINITY;
        let none = Patch {
            rings: Vec::new(),
            ..good.clone()
        };
        let mut one_corner = good.clone();
        one_corner.rings.push(vec![v(1.0, 1.0, 10.0)]);
        for bad in [not_finite, endless, none, one_corner] {
            let got = around_a_bad_one(bad);
            areas(&got, 0, [0.0, 0.0, 0.0, 0.0, 900.0], 1e-9);
            assert_eq!(got.parts[1], Shade::Unread);
            areas(&got, 2, [0.0, 0.0, 0.0, 0.0, 900.0], 1e-9);
        }
        for (low, high) in [
            (v(f64::NAN, 0.0, 0.0), v(1.0, 1.0, 1.0)),
            (v(0.0, 0.0, 0.0), v(f64::INFINITY, 1.0, 1.0)),
            // Not known: the least lies above the greatest.
            (v(1.0, 1.0, 1.0), v(0.0, 0.0, 0.0)),
        ] {
            let parts = [
                exact(0, rect(0.0, 0.0, 30.0, 0.0, 30.0, true)),
                exact(1, upright_wall(0.0, 30.0, 10.0, 20.0)),
                unread(2, 0, low, high),
            ];
            let got = run(&parts, z());
            areas(&got, 0, [0.0, 0.0, 0.0, 0.0, 900.0], 1e-9);
            areas(&got, 1, [0.0, 0.0, 0.0, 0.0, 300.0], 1e-9);
        }
    }

    #[test]
    fn an_open_wall_blocks_as_a_box() {
        // A round wall whose loop runs up a seam and back holds no area. It may reach twice its
        // radius from the seam, so its corners grown by 2 × 5 are the box x -5..15, y -10..10,
        // z -10..20.
        let seam = vec![v(5.0, 0.0, 0.0), v(5.0, 0.0, 10.0)];
        let line = cylinder(v(0.0, 0.0, 0.0), z(), 5.0, 1.0, vec![seam]);
        let parts = [
            exact(0, rect(-20.0, -10.0, 20.0, -10.0, 10.0, true)),
            exact(1, line),
        ];
        let got = run(&parts, z());
        // 30 × 20, of it 20 × 20 under the box.
        areas(&got, 0, [200.0, 0.0, 0.0, 0.0, 400.0], 1e-9);
        assert_eq!(got.parts[1], Shade::Unread);

        // A flat one has no shadow to speak of, and is not measured either.
        let parts = [exact(0, wall(&[(0.0, 1.0), (30.0, 1.0)]))];
        assert_eq!(run(&parts, z()).parts, [Shade::Unread]);
    }

    /// The point turned by 0.7 round the line through (1, 2, 3).
    fn turn(p: Vec3) -> Vec3 {
        let a = v(1.0, 2.0, 3.0).normalized().unwrap();
        let (sin, cos) = det::sin_cos(0.7);
        p * cos + a.cross(p) * sin + a * (a.dot(p) * (1.0 - cos))
    }

    #[test]
    fn a_scene_turned_as_a_whole_measures_the_same() {
        let turned = roofed().map(|mut p| {
            if let Shape::Plane { normal, on } = &mut p.shape {
                (*normal, *on) = (turn(*normal), turn(*on));
            }
            for corner in p.rings.iter_mut().flatten() {
                *corner = turn(*corner);
            }
            p
        });
        let got = run(&numbered(turned), turn(z()));
        areas(&got, 0, [0.0, 0.0, 0.0, 300.0, 0.0], 1e-6);
        areas(&got, 1, [0.0, 0.0, 0.0, 900.0, 0.0], 1e-6);
        areas(&got, 2, [300.0, 0.0, 0.0, 900.0, 0.0], 1e-6);
        assert!(measured(&got, 0).level);
    }

    /// The whole cylinder of radius 10 along Y from 0 to 30.
    fn lying(outward: f64) -> Patch {
        let (x, up) = (v(1.0, 0.0, 0.0), z());
        let along = v(0.0, 30.0, 0.0);
        let mut ring = arc(v(0.0, 0.0, 0.0), 10.0, x, up, 0.0, TAU);
        ring.extend(arc(along, 10.0, x, up, TAU, 0.0));
        cylinder(
            v(0.0, 0.0, 0.0),
            v(0.0, 1.0, 0.0),
            10.0,
            outward,
            vec![ring],
        )
    }

    /// A round face of radius 100 over a floor of 100 × 100, `gap` above it where they come
    /// closest. Its axis runs along Y, or along X when `turned`.
    fn trough(gap: f64, turned: bool) -> Shades {
        let (x, along) = if turned {
            (v(0.0, 1.0, 0.0), v(1.0, 0.0, 0.0))
        } else {
            (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0))
        };
        let (from, to) = (-TAU / 3.0, -TAU / 6.0);
        let middle = v(0.0, 0.0, 100.0 + gap);
        let mut ring = arc(middle, 100.0, x, z(), from, to);
        ring.extend(arc(middle + along * 100.0, 100.0, x, z(), to, from));
        let round = cylinder(middle, along, 100.0, 1.0, vec![ring]);
        let floor = if turned {
            rect(0.0, 0.0, 100.0, -50.0, 50.0, true)
        } else {
            rect(0.0, -50.0, 50.0, 0.0, 100.0, true)
        };
        run(&[exact(0, floor), exact(1, round)], z())
    }

    /// The place in the middle, where the two touch, says nothing of the rest.
    #[test]
    fn a_round_face_that_touches_a_flat_one_still_covers_it() {
        for gap in [0.0, 5e-7, 2e-6, 1.0] {
            for turned in [false, true] {
                let got = trough(gap, turned);
                areas(&got, 0, [0.0, 0.0, 0.0, 1e4, 0.0], 0.1);
                // π/3 × 100 × 100.
                areas(&got, 1, [0.0, 0.0, 0.0, 10_471.976, 0.0], 0.1);
            }
        }
    }

    /// A pin of radius 10 lying in an open trough of radius `trough`, both 20° off the
    /// direction, which touch along a line `turn` round from the lowest one. Of the pin, how
    /// much is free upwards, free downwards and covered.
    fn pin_in_a_trough(trough: f64, turn: f64) -> [f64; 3] {
        let (sin, cos) = det::sin_cos(20f64.to_radians());
        let (x, axis, rise) = (v(1.0, 0.0, 0.0), v(0.0, sin, cos), v(0.0, -cos, sin));
        let round =
            |middle: Vec3, radius: f64, outward: f64, [from, to]: [f64; 2], turns: [f64; 2]| {
                // As the kernel draws circles of these sizes: 256 lines a turn, whatever the radius.
                let count = ((turns[1] - turns[0]) / TAU * 256.0).round() as u32;
                let end = |along: f64| -> Vec<Vec3> {
                    let at = |i: u32| {
                        let (sin, cos) = det::sin_cos(turns[0] + TAU / 256.0 * f64::from(i));
                        middle + axis * along + (x * cos + rise * sin) * radius
                    };
                    (0..=count).map(at).collect()
                };
                let mut ring = end(from);
                ring.extend(end(to).into_iter().rev());
                cylinder(middle, axis, radius, outward, vec![ring])
            };
        let (away, down) = det::sin_cos(turn);
        let middle = (x * away - rise * down) * (trough - 10.0);
        let parts = [
            exact(0, round(middle, 10.0, 1.0, [0.0, 40.0], [0.0, TAU])),
            exact(
                1,
                round(
                    v(0.0, 0.0, 0.0),
                    trough,
                    -1.0,
                    [-30.0, 70.0],
                    [-TAU / 2.0, 0.0],
                ),
            ),
        ];
        let got = run(&parts, z());
        let pin = measured(&got, 0);
        [pin.up, pin.down, pin.blocked]
    }

    /// Both are steep, and their outlines leave them the same way beside the line.
    #[test]
    fn a_steep_pin_that_touches_its_trough_is_covered_there_too() {
        for trough in [10.5, 12.0, 13.0] {
            for turn in [0.0, TAU / 512.0, 0.1] {
                let got = pin_in_a_trough(trough, turn);
                // Each half of the pin is π × 10 × 40.
                for (got, want) in got.into_iter().zip([1256.637, 0.0, 1256.637]) {
                    assert!(
                        (got - want).abs() < 0.01,
                        "trough {trough}, turn {turn}: {got}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_halves_of_a_lying_hole_shade_each_other() {
        let got = run(&[exact(0, lying(-1.0))], z());
        // 2π × 10 × 30, all of it.
        areas(&got, 0, [0.0, 0.0, 0.0, 1884.956, 0.0], 0.01);
        let hole = measured(&got, 0);
        assert!(hole.whole && hole.level);
        assert_eq!(hole.blocked_by, [0]);
        // π × 10 × 30 on each side of a boss.
        let got = run(&[exact(0, lying(1.0))], z());
        areas(&got, 0, [942.478, 942.478, 0.0, 0.0, 0.0], 0.01);
    }

    /// The squares of how far out it lies must not swallow its radius.
    #[test]
    fn a_hole_far_from_the_origin_is_covered_as_one_beside_it() {
        for up in [0.0, 1e4, 1e6, 1e8, -5e8] {
            let to = v(0.0, 0.0, up);
            let mut hole = lying(-1.0);
            if let Shape::Cylinder { origin, .. } = &mut hole.shape {
                *origin += to;
            }
            for corner in hole.rings.iter_mut().flatten() {
                *corner += to;
            }
            let got = run(&[exact(0, hole)], z());
            let got = measured(&got, 0);
            // 2π × 10 × 30, all of it.
            assert!((got.blocked - 1884.956).abs() < 0.01, "{up}: {got:?}");
        }
    }

    #[test]
    fn a_flat_face_and_a_round_one_shade_each_other() {
        let lid = rect(20.0, 0.0, 12.0, 0.0, 30.0, false);
        let got = run(&[exact(0, lying(1.0)), exact(1, lid)], z());
        // Above the boss, the quarter with x over 0 is under the lid: π/2 × 10 × 30.
        areas(&got, 0, [471.239, 942.478, 0.0, 471.239, 0.0], 0.01);
        assert_eq!(measured(&got, 0).blocked_by, [1]);
        // Of the lid's 12 × 30, 10 × 30 is over the boss.
        areas(&got, 1, [0.0, 60.0, 0.0, 300.0, 0.0], 0.01);
    }

    #[test]
    fn a_wall_told_by_a_slope_beside_it_is_not_level() {
        // A roof that rises 1 for each unit of the way `along`, from 5.
        let under = |along: Vec3| {
            let corners = [(10.0, 0.0), (40.0, 0.0), (40.0, 10.0), (10.0, 10.0)];
            let corners = corners.map(|(x, y)| {
                let at = v(x, y, 5.0);
                at + z() * (at - v(10.0, 0.0, 0.0)).dot(along)
            });
            let parts = [
                exact(0, upright_wall(0.0, 10.0, 0.0, 10.0)),
                exact(1, flat(along - z(), &corners)),
                exact(2, shelf(2, 0.0, 0.0, 10.0, true)),
            ];
            run(&parts, z())
        };
        // Along the wall the height is 5 + y up to y = 5, then 10: 37.5 + 50 of 100. The roof's
        // edge is a straight line there, so this is exact.
        let got = under(v(0.0, 1.0, 0.0));
        areas(&got, 0, [0.0, 0.0, 12.5, 87.5, 0.0], 1e-9);
        assert!((0..3).all(|i| measured(&got, i).level));
        // Away from the wall it is 5 high at the wall, and 0.003 higher where it is looked up.
        let got = under(v(1.0, 0.0, 0.0));
        areas(&got, 0, [0.0, 0.0, 49.97, 50.03, 0.0], 1e-9);
        assert!(!measured(&got, 0).level);
        assert!(measured(&got, 1).level && measured(&got, 2).level);
    }

    /// On each of 100 places 20 apart: a floor of 10 × 10, a lid over half of it and a wall
    /// under the lid at its edge.
    fn many() -> Vec<Part> {
        let mut patches = Vec::new();
        for i in 0..100 {
            let (x, y) = (f64::from(i % 10) * 20.0, f64::from(i / 10) * 20.0);
            patches.push(rect(0.0, x, x + 10.0, y, y + 10.0, true));
            patches.push(rect(10.0, x, x + 5.0, y, y + 10.0, false));
            let corners = [
                v(x, y, 2.0),
                v(x, y + 10.0, 2.0),
                v(x, y + 10.0, 8.0),
                v(x, y, 8.0),
            ];
            patches.push(flat(v(1.0, 0.0, 0.0), &corners));
        }
        numbered(patches)
    }

    fn on_one_cell(parts: &[Part]) -> Shades {
        let stopped = || false;
        let mut poll = Poll::new(&stopped, None);
        shade_on(parts, z(), &tolerances(), &mut poll, 1).unwrap()
    }

    #[test]
    fn many_parts_measure_as_they_do_one_by_one() {
        let parts = many();
        let got = run(&parts, z());
        for place in 0..100 {
            let first = 3 * place;
            areas(&got, first, [50.0, 0.0, 0.0, 50.0, 0.0], 1e-9);
            areas(&got, first + 1, [0.0, 0.0, 0.0, 50.0, 0.0], 1e-9);
            // 10 × 6, under the lid and over the floor.
            areas(&got, first + 2, [0.0, 0.0, 0.0, 60.0, 0.0], 1e-9);
            assert_eq!(measured(&got, first + 2).blocked_by, [first, first + 1]);
        }
        assert_eq!(got, on_one_cell(&parts));
    }

    #[test]
    fn a_wide_part_among_many_small_ones_sees_them_all() {
        let mut patches = vec![rect(0.0, 0.0, 200.0, 0.0, 200.0, true)];
        for i in 0..400 {
            let (x, y) = (f64::from(i % 20) * 10.0, f64::from(i / 20) * 10.0);
            patches.push(rect(10.0, x + 2.0, x + 3.0, y + 2.0, y + 3.0, false));
        }
        let parts = numbered(patches);
        let got = run(&parts, z());
        // 200 × 200 less 400 squares of 1 × 1.
        areas(&got, 0, [39_600.0, 0.0, 0.0, 400.0, 0.0], 1e-6);
        assert_eq!(measured(&got, 0).blocked_by.len(), 400);
        for i in 1..=400 {
            areas(&got, i, [0.0, 0.0, 0.0, 1.0, 0.0], 1e-9);
        }
        assert_eq!(got, on_one_cell(&parts));
    }

    #[test]
    fn a_stop_request_ends_the_shading() {
        let stopped = || true;
        let mut poll = Poll::new(&stopped, None);
        let got = shade(&block(), z(), &tolerances(), &mut poll);
        assert_eq!(got, Err(Halt::Stopped));
    }

    #[test]
    fn a_direction_or_tolerance_that_cannot_be_used_measures_nothing() {
        let parts = block();
        let none = vec![Shade::Unread; 6];
        for up in [
            v(0.0, 0.0, 0.0),
            v(f64::NAN, 0.0, 1.0),
            v(0.0, 0.0, f64::INFINITY),
            v(1e300, 1e300, 1e300),
        ] {
            let got = run(&parts, up);
            assert_eq!(got.parts, none, "{up:?}");
            assert!(!got.spent);
        }
        let good = tolerances();
        for tol in [
            Tolerances {
                angle: f64::NAN,
                ..good
            },
            Tolerances {
                height: f64::INFINITY,
                ..good
            },
            Tolerances {
                piece_height: f64::NAN,
                ..good
            },
            Tolerances {
                overlap: f64::NAN,
                ..good
            },
        ] {
            let stopped = || false;
            let mut poll = Poll::new(&stopped, None);
            assert_eq!(shade(&parts, z(), &tol, &mut poll).unwrap().parts, none);
        }
        assert_eq!(run(&[], z()).parts, Vec::new());
    }

    #[test]
    fn a_wall_finds_what_stops_just_short_of_it() {
        // The roof and floor begin 0.001 off the wall, within 3 × their error of 0.001.
        let parts = [
            exact(0, upright_wall(0.0, 30.0, 10.0, 20.0)),
            exact(1, rect(20.0, 10.001, 40.0, 0.0, 30.0, false)),
            exact(2, rect(10.0, 10.001, 40.0, 0.0, 30.0, true)),
        ];
        areas(&run(&parts, z()), 0, [0.0, 0.0, 0.0, 300.0, 0.0], 1e-9);

        // A roof whose own error is 0.1 is looked up 0.3 off the wall, and begins 0.2 off it.
        let rough = Patch {
            face: 1,
            error: 0.1,
            ..rect(20.0, 10.2, 40.0, 0.0, 30.0, false)
        };
        let parts = [
            exact(0, upright_wall(0.0, 30.0, 10.0, 20.0)),
            Part::Exact(rough),
            exact(2, rect(10.0, 10.0, 40.0, 0.0, 30.0, true)),
        ];
        areas(&run(&parts, z()), 0, [0.0, 0.0, 0.0, 300.0, 0.0], 1e-9);

        // A box 0.2 off a wall whose own error is 0.1 is looked up 0.3 off it.
        let rough = Patch {
            error: 0.1,
            ..upright_wall(0.0, 30.0, 10.0, 20.0)
        };
        let parts = [
            Part::Exact(rough),
            unread(1, 0, v(10.2, 0.0, 15.0), v(40.0, 30.0, 25.0)),
            exact(2, rect(10.0, 10.0, 40.0, 0.0, 30.0, true)),
        ];
        areas(&run(&parts, z()), 0, [0.0, 0.0, 0.0, 0.0, 300.0], 1e-9);
    }

    #[test]
    fn a_closed_round_cavity_is_covered_all_over() {
        // One loop: round the floor, up the seam, back round the top and down again.
        let mut ring = circle(12.0, 0.0, SAG);
        ring.extend(circle(12.0, 30.0, SAG).into_iter().rev());
        let disc = |height: f64, out: f64| flat(v(0.0, 0.0, out), &circle(12.0, height, SAG));
        let parts = numbered([
            cylinder(v(0.0, 0.0, 0.0), z(), 12.0, -1.0, vec![ring]),
            disc(0.0, 1.0),
            disc(30.0, -1.0),
        ]);
        let got = run(&parts, z());
        // 2π × 12 × 30, and π × 12² for each end.
        areas(&got, 0, [0.0, 0.0, 0.0, 2261.947, 0.0], 0.01);
        areas(&got, 1, [0.0, 0.0, 0.0, 452.389, 0.0], 0.1);
        areas(&got, 2, [0.0, 0.0, 0.0, 452.389, 0.0], 0.1);
        assert!((0..3).all(|i| measured(&got, i).whole));
        assert_eq!(measured(&got, 0).blocked_by, [1, 2]);
    }

    #[test]
    fn another_solid_covers_with_either_side() {
        // A box pressed on top of another, and a lone face of a third solid over both that
        // faces up.
        let mut patches = cuboid(0, [0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).to_vec();
        patches.push(Patch {
            solid: 1,
            ..rect(20.0, 0.0, 5.0, 0.0, 10.0, true)
        });
        let got = run(&numbered(patches), z());
        // Half the top, 5 × 10, lies under a face that faces the same way.
        areas(&got, 0, [50.0, 0.0, 0.0, 50.0, 0.0], 1e-9);
        assert_eq!(measured(&got, 0).blocked_by, [6]);
    }

    #[test]
    fn a_short_stretch_is_level_under_a_steep_roof_and_not_under_a_round_one() {
        // A wall 0.04 long under a roof that rises 4 over it.
        let roof = flat(
            v(0.0, 100.0, -1.0),
            &[
                v(10.0, 0.0, 5.0),
                v(40.0, 0.0, 5.0),
                v(40.0, 0.04, 9.0),
                v(10.0, 0.04, 9.0),
            ],
        );
        let under = |roof: Patch| {
            let parts = [
                exact(0, upright_wall(0.0, 0.04, 0.0, 10.0)),
                exact(1, roof),
                exact(2, shelf(2, 0.0, 0.0, 0.04, true)),
            ];
            run(&parts, z())
        };
        // From 5 to 9, 7 on average: 0.04 × 7 of 0.04 × 10.
        let got = under(roof);
        areas(&got, 0, [0.0, 0.0, 0.12, 0.28, 0.0], 1e-9);
        assert!(measured(&got, 0).level);
        // The top of an arch of radius 5 about z = 2, off 7 by less than 0.0001.
        let (up, y) = (z(), v(0.0, 1.0, 0.0));
        let mut ring = arc(v(10.0, 0.0, 2.0), 5.0, y, up, 0.0, TAU / 2.0);
        ring.extend(arc(v(40.0, 0.0, 2.0), 5.0, y, up, TAU / 2.0, 0.0));
        let axis = v(1.0, 0.0, 0.0);
        let got = under(cylinder(v(10.0, 0.0, 2.0), axis, 5.0, -1.0, vec![ring]));
        areas(&got, 0, [0.0, 0.0, 0.12, 0.28, 0.0], 1e-5);
        assert!(!measured(&got, 0).level);
    }

    #[test]
    fn unread_parts_alone_notice_a_stop_and_a_limit() {
        let parts = [
            unread(0, 0, v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0)),
            unread(1, 0, v(2.0, 0.0, 0.0), v(3.0, 1.0, 1.0)),
        ];
        let stopped = || true;
        let mut poll = Poll::new(&stopped, None);
        assert_eq!(
            shade(&parts, z(), &tolerances(), &mut poll),
            Err(Halt::Stopped)
        );
        let running = || false;
        for (limit, spent) in [(0, true), (1, true), (2, false)] {
            let mut poll = Poll::new(&running, Some(limit));
            let got = shade(&parts, z(), &tolerances(), &mut poll).unwrap();
            assert_eq!(got.parts, [Shade::Unread, Shade::Unread]);
            assert_eq!(got.spent, spent, "limit {limit}");
        }
    }

    #[test]
    fn a_blocker_that_cannot_be_seen_again_leaves_the_round_face_unread() {
        let view = View::along(z()).unwrap();
        let hole = read(lying(-1.0));
        let lid = read(rect(20.0, 0.0, 12.0, 0.0, 30.0, false));
        // Seen along the direction as a lid, but its patch can't be read a second time.
        let broken = Patch {
            shape: Shape::Plane {
                normal: v(0.0, 0.0, 0.0),
                on: v(0.0, 0.0, 0.0),
            },
            ..lid.clone()
        };
        let seen = |patch: &Patch, side| Seen::new(patch, &view, side).unwrap().unwrap();
        let blockers = vec![
            Blocker {
                patch: &hole,
                seen: seen(&hole, 1.0),
            },
            Blocker {
                patch: &broken,
                seen: seen(&lid, -1.0),
            },
        ];
        let rects = blockers.iter().map(Blocker::rect).collect();
        let cover = Cover {
            grid: Grid::new(rects, 1, 0, &mut Poll::new(&|| false, None)).unwrap(),
            blockers,
            view,
            tol: tolerances(),
        };
        let stopped = || false;
        let got = cover.judge(&[Judged::Faces(0..1)], &mut Poll::new(&stopped, None));
        assert_eq!(got, Ok(None));
    }

    /// A flat patch as a piece of a curved face, 0.05 beside it, whose own normals are on the
    /// side `faces`.
    fn piece(patch: Patch, faces: Vec3) -> Patch {
        let Shape::Plane { normal, .. } = patch.shape else {
            panic!("no plane: {patch:?}")
        };
        Patch {
            shape: Shape::Piece { normal, faces },
            error: 0.05,
            ..patch
        }
    }

    /// The level 10 × 10 from x = `from`, `height` up, as a piece.
    fn tile(from: f64, height: f64, up: bool) -> Patch {
        let faces = v(0.0, 0.0, if up { 1.0 } else { -1.0 });
        piece(rect(height, from, from + 10.0, 0.0, 10.0, up), faces)
    }

    #[test]
    fn the_pieces_of_a_face_are_measured_as_one() {
        // Two pieces side by side, one on edge beside them, and a lid over half of one.
        let edge = piece(upright_wall(0.0, 10.0, 0.0, 3.0), v(1.0, 0.0, 0.0));
        let parts = [
            Part::Pieces(vec![tile(0.0, 0.0, true), tile(10.0, 0.0, true), edge]),
            exact(1, rect(5.0, 15.0, 20.0, 0.0, 10.0, false)),
        ];
        let got = run(&parts, z());
        areas(&got, 0, [150.0, 0.0, 30.0, 50.0, 0.0], 1e-9);
        let face = measured(&got, 0);
        assert_eq!((face.blocked_by.as_slice(), face.whole), (&[1][..], false));
        assert!(face.at.unwrap().dist(v(17.5, 5.0, 0.0)) < 1e-9);
        areas(&got, 1, [0.0, 0.0, 0.0, 50.0, 0.0], 1e-9);

        // It is kept as a whole or not at all.
        let stopped = || false;
        let mut poll = Poll::new(&stopped, None);
        let full = shade(&parts, z(), &tolerances(), &mut poll).unwrap();
        for limit in 0..poll.used() {
            let mut poll = Poll::new(&stopped, Some(limit));
            let got = shade(&parts, z(), &tolerances(), &mut poll).unwrap();
            assert!(got.spent);
            assert!(got.parts[0] == full.parts[0] || got.parts[0] == Shade::NotReached);
        }
    }

    #[test]
    fn a_face_with_a_piece_that_cannot_be_used_is_unread() {
        let mut bad = tile(10.0, 10.0, false);
        bad.shape = Shape::Box;
        let floor = || exact(1, rect(0.0, 0.0, 40.0, 0.0, 10.0, true));
        let got = run(
            &[Part::Pieces(vec![tile(0.0, 10.0, false), bad]), floor()],
            z(),
        );
        assert_eq!(got.parts[0], Shade::Unread);
        // All of it may lie anywhere in the box around both.
        areas(&got, 1, [200.0, 0.0, 0.0, 0.0, 200.0], 1e-9);

        // Without any piece nothing is known of it.
        let got = run(&[Part::Pieces(Vec::new()), floor()], z());
        assert_eq!(got.parts[0], Shade::Unread);
        areas(&got, 1, [0.0, 0.0, 0.0, 0.0, 400.0], 1e-9);
    }

    /// Listing what may cover the faces takes long where there are many pieces, so it counts too:
    /// one step for a piece, and one at least for its place in the grid.
    #[test]
    fn getting_many_pieces_ready_counts() {
        let small = |i: u32| {
            let from = 20.0 + 2.0 * f64::from(i);
            piece(rect(0.0, from, from + 1.0, 0.0, 1.0, true), z())
        };
        let parts = [
            exact(0, rect(0.0, 0.0, 10.0, 0.0, 10.0, true)),
            Part::Pieces((0..2000).map(small).collect()),
        ];
        let (view, running) = (View::along(z()).unwrap(), || false);
        let mut poll = Poll::new(&running, None);
        for part in &parts {
            assert!(
                read_alone(part, &view, &tolerances(), &mut poll)
                    .unwrap()
                    .is_some()
            );
        }
        let read = poll.used();
        let first = |limit: u64| {
            let mut poll = Poll::new(&running, Some(limit));
            let got = shade(&parts, z(), &tolerances(), &mut poll).unwrap();
            assert!(got.spent);
            got.parts
        };
        assert_eq!(
            first(read + 2 * 2000),
            [Shade::NotReached, Shade::NotReached]
        );
        assert!(matches!(first(read + 20 * 2000)[0], Shade::Measured(_)));
    }

    /// A piece lies a little beside its face, so what is only that much further doesn't cover it.
    #[test]
    fn a_piece_is_given_more_height_than_a_flat_face() {
        let floor = |curved: bool| {
            if curved {
                Part::Pieces(vec![tile(0.0, 0.0, true)])
            } else {
                exact(0, rect(0.0, 0.0, 10.0, 0.0, 10.0, true))
            }
        };
        for (gap, floor_curved, lid_curved, covers) in [
            (0.004, false, false, true),
            (0.004, true, false, false),
            (0.004, false, true, false),
            (0.006, true, false, true),
            (0.006, false, true, true),
        ] {
            let lid = if lid_curved {
                Part::Pieces(vec![tile(0.0, gap, false)])
            } else {
                exact(1, rect(gap, 0.0, 10.0, 0.0, 10.0, false))
            };
            let got = run(&[floor(floor_curved), lid], z());
            let want = if covers { 100.0 } else { 0.0 };
            for i in 0..2 {
                near(measured(&got, i).blocked, want, 1e-9);
            }
        }
    }

    /// A curved face so close over a flat one that it isn't taken to cover it still makes "free"
    /// coarser there.
    #[test]
    fn a_piece_within_its_height_still_tells_its_error() {
        let parts = [
            exact(0, rect(0.0, 0.0, 10.0, 0.0, 10.0, true)),
            Part::Pieces(vec![tile(0.0, 0.004, false)]),
        ];
        let got = run(&parts, z());
        let floor = measured(&got, 0);
        assert_eq!((floor.blocked, floor.error), (0.0, 0.05));
    }

    /// The pieces of a round wall cut its corners: just off one of them is inside the post still.
    #[test]
    fn a_wall_in_pieces_is_looked_up_clear_of_its_own_error() {
        // The face lies 0.04 out of the piece, and so begins what is over and under it.
        let wall = piece(upright_wall(0.0, 30.0, 10.0, 20.0), v(1.0, 0.0, 0.0));
        let parts = [
            Part::Pieces(vec![wall]),
            exact(1, rect(20.0, 10.04, 40.0, 0.0, 30.0, false)),
            exact(2, rect(10.0, 10.04, 40.0, 0.0, 30.0, true)),
        ];
        areas(&run(&parts, z()), 0, [0.0, 0.0, 0.0, 300.0, 0.0], 1e-9);
    }

    #[test]
    fn each_part_tells_the_largest_error_near_it() {
        let parts = [
            exact(0, rect(0.0, 0.0, 10.0, 0.0, 10.0, true)),
            // Over the first, and nowhere near the second.
            Part::Pieces(vec![Patch {
                face: 2,
                ..tile(0.0, 5.0, false)
            }]),
            exact(1, rect(0.0, 30.0, 40.0, 0.0, 10.0, true)),
            // A wall beside the pieces, and one that isn't.
            exact(3, upright_wall(0.0, 10.0, 0.0, 10.0)),
            exact(4, upright_wall(20.0, 30.0, 0.0, 10.0)),
        ];
        let got = run(&parts, z());
        let errors: Vec<f64> = (0..5).map(|i| measured(&got, i).error).collect();
        assert_eq!(errors, [0.05, 0.05, SAG, 0.05, SAG]);
        // The lid and the wall beside it lie by the pieces; the last wall by the second floor.
        let near = [0, 1, 3].map(|i| measured(&got, i).near.as_slice());
        assert_eq!(near, [&[2][..], &[0], &[0, 2]]);
        assert!([2, 4].iter().all(|&i| !measured(&got, i).near.contains(&2)));
    }

    /// A piece on edge whose face looks up, under a lid over 4 of its 10 and with nothing below: it
    /// is covered from the side its face is on, whatever is free the other way.
    #[test]
    fn a_piece_on_edge_is_judged_from_the_side_its_face_is_on() {
        for side in [1.0, -1.0] {
            let wall = piece(upright_wall(0.0, 10.0, 0.0, 3.0), z() * side);
            let lid = |to: f64| {
                let height = if side > 0.0 { 5.0 } else { -2.0 };
                exact(1, rect(height, 5.0, 20.0, -1.0, to, side < 0.0))
            };
            let sides = |free: f64, blocked: f64| {
                if side > 0.0 {
                    [free, 0.0, 0.0, blocked, 0.0]
                } else {
                    [0.0, free, 0.0, blocked, 0.0]
                }
            };
            for (to, want) in [(11.0, sides(0.0, 30.0)), (4.0, sides(18.0, 12.0))] {
                let got = run(&[Part::Pieces(vec![wall.clone()]), lid(to)], z());
                areas(&got, 0, want, 1e-9);
                assert_eq!(measured(&got, 0).blocked_by, [1]);
            }
            // A floor on the other side is behind its face.
            let height = if side > 0.0 { -2.0 } else { 5.0 };
            let floor = exact(1, rect(height, 5.0, 20.0, -1.0, 11.0, side > 0.0));
            let got = run(&[Part::Pieces(vec![wall.clone()]), floor], z());
            areas(&got, 0, sides(30.0, 0.0), 1e-9);
        }
    }

    /// A slender piece that leans by 5e-5 is no wall: its own face looks up, and what lies right
    /// over it covers it, though that reaches less far out than a wall is looked up.
    #[test]
    fn a_steep_piece_is_no_wall() {
        // 10 long and 100 high, leaning in by 0.005 upwards, under a lid that ends 0.01 beyond.
        let corners = [
            v(10.0, 0.0, 0.0),
            v(10.0, 10.0, 0.0),
            v(9.995, 10.0, 100.0),
            v(9.995, 0.0, 100.0),
        ];
        let steep = piece(flat(v(100.0, 0.0, 0.005), &corners), z());
        let lid = exact(1, rect(101.0, 0.0, 10.01, -1.0, 11.0, false));
        let got = run(&[Part::Pieces(vec![steep]), lid], z());
        areas(&got, 0, [0.0, 0.0, 0.0, 1000.0, 0.0], 1e-3);
    }

    /// The side of a piece is told by one rule: a face that is level within the angle has none, and
    /// one without a direction can't be told.
    #[test]
    fn a_piece_whose_face_has_no_direction_is_unread() {
        let lean = v(3.0, 0.0, 1.5);
        let at = |normal: Vec3, faces: Vec3| {
            let wall = upright_wall(0.0, 10.0, 0.0, 3.0);
            let shape = Shape::Piece { normal, faces };
            run(&[Part::Pieces(vec![Patch { shape, ..wall }])], z())
        };
        for normal in [lean, v(1.0, 0.0, 0.0)] {
            for faces in [v(0.0, 0.0, 0.0), z() * 1e-300] {
                assert_eq!(at(normal, faces).parts, [Shade::Unread], "{normal:?}");
            }
        }
        for normal in [lean, v(1.0, 0.0, 0.0)] {
            for (faces, want) in [
                (v(1.0, 0.0, 0.5e-6), [0.0, 0.0, 30.0]),
                (v(-1.0, 0.0, 0.0), [0.0, 0.0, 30.0]),
            ] {
                let [a, b, c] = want;
                areas(&at(normal, faces), 0, [a, b, c, 0.0, 0.0], 1e-9);
            }
        }
    }

    /// So far off that its place in the picture is no finite number, a piece has an area still, but
    /// what lies on the side its face is on can't be told.
    #[test]
    fn a_piece_that_cannot_be_looked_up_one_way_is_unread() {
        let far = v(1.3e308, 1.3e308, 0.0);
        let out = v(1.0, 1.0, 0.0) * det::sqrt(0.5);
        let (along, high) = (v(-1.0, 1.0, 0.0) * 1e295, z() * 1e-290);
        let corners = [far, far + along, far + along + high, far + high];
        let on = |faces: Vec3| {
            let wall = piece(flat(out, &corners), faces);
            run(&[Part::Pieces(vec![wall])], z())
        };
        // √2 × 1e295 × 1e-290: a wall that is free both ways, or one that can't be told.
        let area = 1e5 * det::sqrt(2.0);
        areas(&on(out), 0, [0.0, 0.0, area, 0.0, 0.0], 0.01 * area);
        assert_eq!(on(z()).parts, [Shade::Unread]);
    }

    /// Where a curved face turns over, a piece may lean back from the side its face is on. What
    /// covers it there covers it, whatever is free the other way.
    #[test]
    fn a_piece_that_leans_back_is_judged_from_the_side_its_face_is_on() {
        // 10 long and 3 high, leaning out by 0.01 upwards, so its own plane faces down.
        let corners = [
            v(10.0, 0.0, 0.0),
            v(10.0, 10.0, 0.0),
            v(10.01, 10.0, 3.0),
            v(10.01, 0.0, 3.0),
        ];
        let leaning = piece(flat(v(3.0, 0.0, -0.01), &corners), z());
        let lid = |to: f64| exact(1, rect(5.0, 5.0, 20.0, -1.0, to, false));
        let on = |lid: Part| run(&[Part::Pieces(vec![leaning.clone()]), lid], z());
        let got = on(lid(4.0));
        areas(&got, 0, [18.0, 0.0, 0.0, 12.0, 0.0], 1e-9);
        assert_eq!(measured(&got, 0).blocked_by, [1]);
        areas(&on(lid(11.0)), 0, [0.0, 0.0, 0.0, 30.0, 0.0], 1e-9);
        // What is only under it is behind its face.
        let floor = exact(1, rect(-1.0, 5.0, 20.0, -1.0, 11.0, true));
        areas(&on(floor), 0, [30.0, 0.0, 0.0, 0.0, 0.0], 1e-9);
    }

    /// A piece that leans back is looked at as a wall, but in the picture it is no line: it covers
    /// what lies under it.
    #[test]
    fn a_piece_that_leans_back_casts_its_shadow() {
        let corners = [
            v(10.5, 0.0, 5.0),
            v(10.5, 10.0, 5.0),
            v(10.0, 10.0, 8.0),
            v(10.0, 0.0, 8.0),
        ];
        let leaning = Patch {
            face: 1,
            ..piece(flat(v(3.0, 0.0, 0.5), &corners), z() * -1.0)
        };
        let parts = [
            exact(0, rect(0.0, 5.0, 15.0, 0.0, 10.0, true)),
            Part::Pieces(vec![leaning]),
        ];
        let got = run(&parts, z());
        // 0.5 × 10 of 10 × 10; and the piece, 10 × √(0.5² + 3²) but seen as a wall 3 high, over it.
        areas(&got, 0, [95.0, 0.0, 0.0, 5.0, 0.0], 1e-9);
        assert_eq!(measured(&got, 0).blocked_by, [1]);
        areas(&got, 1, [0.0, 0.0, 0.0, 30.0, 0.0], 1e-9);
    }

    /// Where a curved face turns over, a piece may stand on edge while its face still looks up.
    #[test]
    fn a_free_piece_on_edge_goes_to_the_side_its_face_is_on() {
        let on = |faces: Vec3| {
            let wall = piece(upright_wall(0.0, 10.0, 0.0, 3.0), faces);
            run(&[Part::Pieces(vec![wall])], z())
        };
        areas(&on(z()), 0, [30.0, 0.0, 0.0, 0.0, 0.0], 1e-9);
        areas(&on(z() * -1.0), 0, [0.0, 30.0, 0.0, 0.0, 0.0], 1e-9);
        areas(&on(v(1.0, 0.0, 0.0)), 0, [0.0, 0.0, 30.0, 0.0, 0.0], 1e-9);
    }
}
