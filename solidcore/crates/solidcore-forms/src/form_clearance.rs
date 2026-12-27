//! Not upstream: whether a subdivision surface keeps a distance from a body, over the whole
//! surface and decided only where it is proved ([`clearance`]).
//!
//! **What is proved.** `sd(x)` is the distance of `x` from the body's material, negative inside
//! it. For an offset `o` and a tolerance `T`, [`Answer::Kept`] states for every point `x` of the
//! limit surface over the faces asked about:
//!
//! - `o >= 0`: `sd(x) >= o - T`. For `o = 0` the surface may touch the body and cuts at most `T`
//!   into it.
//! - `o < 0`: `sd(x) <= o + T`: inside the material everywhere, at least `|o| - T` deep.
//! - a body without material (a sheet), `o > T`: the distance from it is at least `o - T`.
//!
//! **How.** The surface is cut into cells ([`crate::form_limit`]) and the body's faces into
//! pieces ([`target`]), each in the hull of its control points. Every cell must be at least `g`
//! from every piece of every face, by a plane between the two hulls ([`separate`]), or be split.
//! A plane loses how far a cell is bent, not how large it is, so a flat fit exactly at the offset
//! is proved on its first cells, and a concentric one on cells of about `sqrt(8 T r)`. A pin or a
//! ridge has pieces of its own, so a cell it goes through is never separated from them, however
//! thin it is.
//!
//! Then the side. A connected part of the surface all of which is at least `g` from every face is
//! on one side of the material: to change sides it would have to cross a face, or pass between
//! two faces at their edge. A gap there is within the edge's tolerance of the edge's curve, and
//! the curve within it of each face, so for `g` above twice the body's largest tolerance no path
//! passes. One point of each part is classified.
//!
//! With `g = |o| - T` that is the statement. Where `|o| - T` is not above twice the tolerance (the
//! surface may touch), a *shadow* is proved in its place: every control point moved by at most
//! `t < T` away from where the surface must not be. The surface is a mean of its control points,
//! so no point of it moves farther than `t`, and a shadow proved on the right side and
//! `max(|o| - T + t, 2 tolerance)` from every face proves `sd >= o - T` (or its mirror image) for
//! the surface.
//!
//! **What is measured.** [`Answer::Broken`] means that a point of the surface was measured
//! ([`closest_to_points`] and the body's classification) too near or on the wrong side. Neither
//! proved nor broken is [`Answer::Unproven`], with the reason.
//!
//! Every bound includes its rounding; a comparison with NaN proves nothing. The work is counted in
//! looks, each at one cell or one point of the surface; the answers about one edit share
//! [`MAX_LOOKS`] of them. It polls the kernel's cancel token. No recursion.

use solidcore_kernel::sort::{CollectBTree as _, SliceSort as _};
pub mod raise;
mod round;
mod separate;
mod target;

use std::collections::VecDeque;

use crate::form_limit::{largest, Cell, ControlCage, Cut, Links, Place, Weights};
use solidcore_kernel::eval::vec::VecExt;
use solidcore_kernel::geom::certified::gamma;
use solidcore_kernel::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::query::api_queries::closest_to_points;
use solidcore_kernel::query::brep::BrepQuery;
use solidcore_kernel::query::contact::classified_material;
use solidcore_kernel::topology::{Brep, BrepId};
use solidcore_kernel::{Point3, Result, SolidError, Vec3};

use target::{boxed, Near, Target};

const OP: &str = "query::clearance";

/// The looks to begin with for all answers about one edit. Each answer takes at most half of those
/// left, so there are some for the next.
pub const MAX_LOOKS: usize = 1 << 20;
/// The places measured exactly for the smallest distance reported.
const MEASURED: usize = 16;
/// The most times the cells around those places are cut for it.
const LOWERED: usize = 24;
/// Cells waiting beyond which the newest is taken first, so few wait.
const WAITING: usize = 1 << 14;

/// Why nothing was proved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The looks were used up, the body's tree of pieces is full, or cells stayed undecided down
    /// to the smallest.
    WorkLimit,
    /// A face of the body has no form whose control points enclose it, or no boundary (a whole
    /// sphere or torus without a loop), which the kernel's closest-point measure does not see.
    TargetSurface,
    /// The body's own tolerance is too coarse for the offset and tolerance asked.
    TargetTolerance,
    /// The side of the material a part of the surface lies on was not decided.
    Side,
    /// The body is a sheet: at an offset of nothing it has no side to keep to.
    Sheet,
}

/// The answer of [`clearance`] (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Proved for the whole surface asked about.
    Kept,
    /// A point of the surface was measured that does not keep it.
    Broken,
    /// Neither.
    Unproven(Why),
}

/// What [`clearance`] found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clearance {
    /// Whether the offset is kept.
    pub answer: Answer,
    /// Of the places measured the one that keeps it least: its signed distance from the material
    /// and where it is. The surface may be a little lower between the places measured; what
    /// holds for all of it is the answer.
    pub least: Option<(f64, Point3)>,
    /// How many cells of the surface were compared with the body.
    pub cells: usize,
}

/// What is asked of the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
    /// The distance to keep from the material; negative: how deep to stay in it.
    pub offset: f64,
    /// How much of it may be missing.
    pub tolerance: f64,
}

/// The distances a proof works with. Values are on the side asked for: `side * sd`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Goal {
    /// 1 to stay outside the material, -1 to stay in it.
    side: f64,
    /// The distance every cell must be proved to have.
    floor: f64,
    /// The distance aimed at.
    aim: f64,
    /// How far the shadow's control points are moved; 0 for none.
    shift: f64,
    /// The least value of the surface itself that is not broken.
    least: f64,
    /// The tolerance asked for.
    tolerance: f64,
}

impl Want {
    /// Refuses distances that are none.
    fn checked(self) -> Result<Self> {
        let Self { offset, tolerance } = self;
        if !(offset.is_finite() && tolerance.is_finite() && tolerance > 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "the offset is finite and the tolerance finite and positive",
            ));
        }
        Ok(self)
    }
}

/// The request, refused before any work and before any answer of "not proved": distances that
/// are distances, faces the cage has, and creases with a sharpness. (What else the subdivision
/// rules refuse of a cage, they refuse where the surface is first made: after the answers that
/// need no surface.)
pub(crate) fn asked(cage: &ControlCage, faces: &[usize], want: Want) -> Result<()> {
    want.checked()?;
    if faces.iter().any(|&face| face >= cage.faces.len()) {
        return Err(SolidError::invalid_input(
            OP,
            "a face the cage does not have",
        ));
    }
    cage.creases_checked()
}

impl Goal {
    /// The goal of a request whose distances are distances ([`asked`]), or why the target
    /// leaves it unproved.
    fn new(want: Want, target: &Target) -> std::result::Result<Self, Why> {
        let Want { offset, tolerance } = want;
        let reach = offset.abs();
        let side = if offset < 0.0 { -1.0 } else { 1.0 };
        // above twice the body's tolerance no path slips between two faces (module docs)
        let passable = 2.0 * target.tolerance * (1.0 + 1e-9);
        let direct = Self {
            side,
            floor: reach - tolerance,
            aim: reach,
            shift: 0.0,
            least: reach - tolerance,
            tolerance,
        };
        if direct.floor > passable {
            return if target.solid || offset > 0.0 {
                Ok(direct)
            } else {
                Err(Why::Sheet)
            };
        }
        if !target.solid {
            return Err(Why::Sheet);
        }
        let shift = tolerance * (1.0 - 1.0 / 1024.0);
        let floor = (reach - (tolerance - shift)).max(passable);
        if floor >= reach + 0.75 * shift {
            return Err(Why::TargetTolerance);
        }
        Ok(Self {
            floor,
            aim: reach + shift,
            shift,
            ..direct
        })
    }
}

/// A place of the surface and how it stands, as [`Target::seen`] sees it.
#[derive(Clone, Debug)]
pub(crate) struct Find {
    /// The place.
    pub(crate) place: Place,
    /// Its distance on the side asked for.
    pub(crate) value: f64,
    /// The unit direction in which that distance grows fastest.
    pub(crate) away: Vec3,
}

/// What looking at the surface's cells found.
struct Exam {
    /// Every cell was proved far enough from every face.
    clear: bool,
    /// A cell's middle could not be seen: the target's tree is full.
    blind: bool,
    /// The cells whose middles stand lowest, lowest first.
    lowest: Vec<Low>,
}

/// A cell, where it is and how its middle stands.
#[derive(Clone)]
struct Low {
    value: f64,
    place: Place,
    cell: Cell,
}

/// Keeps what `low` makes if its `value` is among the [`MEASURED`] lowest.
fn keep_low(lowest: &mut Vec<Low>, value: f64, low: impl FnOnce() -> Low) {
    if lowest.len() >= MEASURED && lowest.last().is_some_and(|last| last.value <= value) {
        return;
    }
    lowest.push(low());
    lowest.sort_by_erased(|a, b| a.value.total_cmp(&b.value));
    lowest.truncate(MEASURED);
}

/// Whether a cell low enough to be a find is cut further.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Depth {
    /// Only until it is small beside what is missing: enough to know where that is.
    Coarse,
    /// Until it is proved or measured to be broken.
    Full,
}

/// A cell waiting to be looked at.
struct Open {
    cell: Cell,
    cuts: Vec<Cut>,
    face: usize,
    near: Vec<Near>,
}

/// A body made ready, and the copy of it the classifications run on.
pub(crate) struct Work<'a> {
    k: &'a mut Kernel,
    b: &'a mut Brep,
    target: Target,
    goal: Goal,
    /// The looks left, and how many of them are not this work's.
    looks: &'a mut usize,
    spared: usize,
}

impl<'a> Work<'a> {
    /// The work on half of `looks`.
    const fn new(
        k: &'a mut Kernel,
        b: &'a mut Brep,
        target: Target,
        goal: Goal,
        looks: &'a mut usize,
    ) -> Self {
        let spared = *looks - *looks / 2;
        Self {
            k,
            b,
            target,
            goal,
            looks,
            spared,
        }
    }

    /// Takes a look; `false` when none is left. Polls the cancel token.
    fn look(&mut self) -> Result<bool> {
        if self.looks.trailing_zeros() >= 5 {
            self.k.check_cancelled(OP)?;
        }
        let left = *self.looks > self.spared;
        if left {
            *self.looks -= 1;
        }
        Ok(left)
    }

    /// Runs `f` with the larger half of the work's looks left kept back for what comes after it.
    fn sparing<R>(&mut self, f: impl FnOnce(&mut Self) -> Result<R>) -> Result<R> {
        let spared = self.spared;
        let left = self.looks.saturating_sub(spared);
        self.spared += left - left / 2;
        let out = f(self);
        self.spared = spared;
        out
    }

    /// How the surface's `faces` stand against the target: every cell is proved at least the
    /// goal's floor from every face, or looked at in its middle and cut. Places below the aim go
    /// to `finds`. A coarse look takes at most half of the work's looks, so one hard place does not
    /// end the work.
    fn examine(
        &mut self,
        cage: &ControlCage,
        links: &Links,
        faces: &[usize],
        depth: Depth,
        mut finds: Option<&mut Vec<Find>>,
    ) -> Result<Exam> {
        let Goal {
            side,
            floor,
            aim,
            tolerance,
            ..
        } = self.goal;
        let fine = 0.125 * tolerance;
        let spared = self.spared;
        if depth == Depth::Coarse {
            self.spared += self.looks.saturating_sub(spared) / 2;
        }
        let mut exam = Exam {
            clear: true,
            blind: false,
            lowest: Vec::new(),
        };
        let mut waiting = VecDeque::new();
        let mut largest = 0.0_f64;
        for &face in faces {
            let cell = Cell::of_face(cage, links, face)?;
            largest = largest.max(diagonal(cell.points()));
            waiting.push_back(Open {
                cell,
                cuts: Vec::new(),
                face,
                near: self.target.all(),
            });
        }
        let mut worst = f64::INFINITY;
        while let Some(open) = if waiting.len() > WAITING {
            waiting.pop_back()
        } else {
            waiting.pop_front()
        } {
            if !self.look()? {
                exam.clear = false;
                break;
            }
            let Open {
                cell,
                cuts,
                face,
                near,
            } = open;
            let bend = cell.bend();
            // a cell is cut small where little is to spare, so the pieces near it become as fine
            let size = diagonal(cell.points());
            let near = self.target.not_clear(
                self.k,
                self.b,
                (cell.points(), cell.error, bend),
                &near,
                (floor, fine.min(0.05 * size)),
            )?;
            // (the middle of a whole face is looked at even when the face is clear: it may be
            // far from the boundary on the wrong side of it)
            if near.is_empty() && !cuts.is_empty() {
                continue;
            }
            let x = cell.centre()?;
            let Some(seen) = self.target.seen(self.k, self.b, x, fine)? else {
                (exam.clear, exam.blind) = (false, true);
                break;
            };
            let mut value = side * seen.distance;
            if value < floor && depth == Depth::Full {
                // the last word is the body's own; without it only the planes decide
                value = match self.measured(&[x])?.first() {
                    Some(&Some(distance)) => side * distance,
                    _ => aim,
                };
            }
            worst = worst.min(value);
            let place = || Place {
                face,
                cuts: cuts.clone(),
            };
            keep_low(&mut exam.lowest, value, || Low {
                value,
                place: place(),
                cell: cell.clone(),
            });
            if let Some(finds) = finds.as_mut().filter(|_| value < aim - 0.1 * tolerance) {
                finds.push(Find {
                    place: place(),
                    value,
                    away: seen.away * side,
                });
            }
            if value < floor {
                exam.clear = false;
                if depth == Depth::Full {
                    break;
                }
            }
            if near.is_empty() {
                continue;
            }
            let missing = aim - worst;
            if depth == Depth::Coarse
                && worst < floor
                && bend < 0.25 * missing
                && size < (4.0 * missing).max(largest / 6.0)
            {
                exam.clear = false;
                continue;
            }
            if size < 0.25 * tolerance {
                exam.clear = false;
                continue;
            }
            for (cut, cell) in cell.split(0.1 * tolerance)? {
                let mut cuts = cuts.clone();
                cuts.push(cut);
                waiting.push_back(Open {
                    cell,
                    cuts,
                    face,
                    near: near.clone(),
                });
            }
        }
        self.spared = spared;
        Ok(exam)
    }

    /// The lowest places around `lowest`, found by cutting their cells as long as that leads lower:
    /// for the distance told, not for the proof.
    fn lower(&mut self, mut lowest: Vec<Low>) -> Result<Vec<Low>> {
        let fine = 0.1 * self.goal.tolerance;
        let least = |lowest: &[Low]| lowest.first().map_or(f64::INFINITY, |low| low.value);
        let mut cells = lowest.clone();
        let mut still = 0;
        'cutting: for _ in 0..LOWERED {
            let before = least(&lowest);
            let mut next = Vec::new();
            for low in &cells {
                for (cut, cell) in low.cell.split(fine)? {
                    if !self.look()? {
                        break 'cutting;
                    }
                    let seen = self.target.seen(self.k, self.b, cell.centre()?, fine)?;
                    let Some(seen) = seen else { continue };
                    let mut place = low.place.clone();
                    place.cuts.push(cut);
                    let value = self.goal.side * seen.distance;
                    keep_low(&mut next, value, || Low { value, place, cell });
                }
            }
            cells = next;
            for low in &cells {
                keep_low(&mut lowest, low.value, || low.clone());
            }
            still = if least(&lowest) < before - fine {
                0
            } else {
                still + 1
            };
            if still == 3 {
                break;
            }
        }
        Ok(lowest)
    }

    /// The cage whose surface is proved: `cage`, or its shadow.
    fn shadow(
        &mut self,
        cage: &ControlCage,
        links: &Links,
        faces: &[usize],
    ) -> Result<ControlCage> {
        let Goal {
            side,
            shift,
            tolerance,
            ..
        } = self.goal;
        let mut moved = cage.clone();
        if shift == 0.0 {
            return Ok(moved);
        }
        for v in links.ring_points(cage, faces) {
            let Some(point) = moved.points.get_mut(v) else {
                continue;
            };
            // where several faces are as near, away from all of them: each look from where the
            // last move led finds the one left too near
            let (from, mut sum, mut by) = (*point, Vec3::ZERO, Vec3::ZERO);
            for _ in 0..4 {
                if !self.look()? {
                    break;
                }
                let seen = self
                    .target
                    .seen(self.k, self.b, from + by, 0.02 * tolerance)?;
                let Some(seen) = seen else { break };
                sum += seen.away * side;
                let Some(unit) = sum.normalized() else { break };
                by = unit * (shift * (1.0 - gamma(16)));
            }
            *point = from + by;
        }
        Ok(moved)
    }

    /// `points` (about the origin) measured on the body itself: each one's signed distance from
    /// the material; `None` where the body gives no answer.
    fn measured(&mut self, points: &[Vec3]) -> Result<Vec<Option<f64>>> {
        let faces = self.b.face_list().to_vec();
        let at: Vec<Point3> = points.iter().map(|&p| p + self.target.origin).collect();
        let found = closest_to_points(self.k, self.b, BrepId::from_index(0), &faces, &at)?;
        let inside = if self.target.solid {
            self.inside(points)?
        } else {
            vec![Some(false); points.len()]
        };
        let mut out = Vec::new();
        for (found, inside) in found.into_iter().zip(inside) {
            let distance = match found {
                Ok(found) => found.distance,
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => {
                    out.push(None);
                    continue;
                }
            };
            out.push(match inside {
                Some(true) if distance > 0.0 => Some(-distance),
                Some(_) => Some(distance),
                // (on the boundary to within the classification's tolerance: the distance is
                // measured, its side is not. Taken on the side asked for it is too low only
                // where it is too low on either side, so it breaks nothing the other side keeps)
                None if distance <= 2.0 * self.target.tolerance => Some(self.goal.side * distance),
                None => None,
            });
        }
        Ok(out)
    }

    /// Whether each of `points` (about the origin) is in the material; `None` on its boundary or
    /// where that is not decided.
    fn inside(&mut self, points: &[Vec3]) -> Result<Vec<Option<bool>>> {
        let zone = brep_zone_tol_3d(self.k, self.b, SmallTopoType::NormalSize);
        // (one query: its search structures are made once)
        let query = BrepQuery::of_brep(self.b);
        let mut out = Vec::new();
        for &p in points {
            self.k.check_cancelled(OP)?;
            let at = p + self.target.origin;
            let class = query.point_3d_classify(self.k, self.b, at, zone, true);
            out.push(classified_material(self.b, class)?);
        }
        Ok(out)
    }

    /// Whether each connected part of `faces`, all of it proved clear, is on the side asked for:
    /// one point of each, the middle of its first face.
    fn on_its_side(
        &mut self,
        cage: &ControlCage,
        links: &Links,
        faces: &[usize],
    ) -> Result<Option<bool>> {
        if !self.target.solid {
            return Ok(Some(true));
        }
        let parts = links.parts(faces).into_iter();
        let middles: Vec<Vec3> = parts
            .map(|face| Cell::of_face(cage, links, face)?.centre())
            .collect::<Result<_>>()?;
        for inside in self.inside(&middles)? {
            match inside {
                None => return Ok(None),
                Some(inside) if inside != (self.goal.side < 0.0) => return Ok(Some(false)),
                Some(_) => {}
            }
        }
        Ok(Some(true))
    }
}

/// The diagonal of the points' box.
fn diagonal(points: &[Vec3]) -> f64 {
    let (low, high) = boxed(points, 0.0);
    (high - low).length()
}

/// The cage about `origin`.
fn about(cage: &ControlCage, origin: Point3) -> ControlCage {
    let far = largest(&cage.points).max(largest(&[origin]));
    let mut moved = cage.clone();
    for p in &mut moved.points {
        *p -= origin;
    }
    // the difference, and the shadow's sum after it
    moved.error += gamma(4) * 2.0 * far;
    moved
}

/// The middle of the body's and the surface's points: what coordinates are taken about.
fn common_origin(b: &Brep, cage: &ControlCage) -> Result<Point3> {
    let mut points = cage.points.clone();
    for &v in b.vertex_list() {
        points.push(b.vertex(v)?.point);
    }
    let (low, high) = boxed(&points, 0.0);
    let middle = (low + high) * 0.5;
    if middle.is_finite() {
        Ok(middle)
    } else {
        Err(SolidError::invalid_input(OP, "a point is not finite"))
    }
}

/// Whether the limit surface over `faces` of `cage` keeps `want` from body `b` (module docs), with
/// at most half of the `looks` left ([`MAX_LOOKS`] for a first answer), which it counts down. Makes
/// the body's missing UV trim curves and changes nothing else of it.
///
/// # Errors
/// `InvalidInput` for an offset or tolerance that is not a distance, a face the cage does not
/// have, or a body without faces; those of the cage's rules, the body's forms and measurements; a
/// cancel.
pub fn clearance(
    k: &mut Kernel,
    b: &mut Brep,
    cage: &ControlCage,
    faces: &[usize],
    want: Want,
    looks: &mut usize,
) -> Result<Clearance> {
    let unproven = |why| Clearance {
        answer: Answer::Unproven(why),
        least: None,
        cells: 0,
    };
    asked(cage, faces, want)?;
    let origin = common_origin(b, cage)?;
    let Some(target) = Target::new(k, b, origin)? else {
        return Ok(unproven(Why::TargetSurface));
    };
    let goal = match Goal::new(want, &target) {
        Ok(goal) => goal,
        Err(why) => return Ok(unproven(why)),
    };
    let faces: Vec<usize> = faces
        .iter()
        .copied()
        .collect_btree_set()
        .into_iter()
        .collect();
    let surface = about(cage, origin);
    let links = surface.links()?;
    let mut work = Work::new(k, b, target, goal, looks);
    let proved = work.shadow(&surface, &links, &faces)?;
    let mut weights = Weights::new(&surface, &links);
    let mut least: Option<(f64, Point3)> = None;
    let mut cells = 0;
    let mut answer = Answer::Unproven(Why::WorkLimit);
    for depth in [Depth::Coarse, Depth::Full] {
        let before = *work.looks;
        let exam = work.examine(&proved, &links, &faces, depth, None)?;
        cells += before - *work.looks;
        // the lowest places, on the surface itself and measured on the body itself; after the
        // coarse look they leave the full look, which decides, the larger half of the looks
        let lowest = if depth == Depth::Coarse {
            work.sparing(|work| work.lower(exam.lowest))?
        } else {
            work.lower(exam.lowest)?
        };
        let mut at = Vec::new();
        for low in lowest {
            at.push(
                weights
                    .of_watched(&low.place, &|| work.k.check_cancelled(OP))?
                    .into_iter()
                    .filter_map(|(id, w)| Some(*surface.points.get(id)? * w))
                    .fold(Vec3::ZERO, |sum, p| sum + p),
            );
        }
        for (&x, distance) in at.iter().zip(work.measured(&at)?) {
            if let Some(distance) = distance {
                if least.is_none_or(|(d, _)| goal.side * distance < goal.side * d) {
                    least = Some((distance, x + origin));
                }
            }
        }
        // A place is measured where the stored control points put it. The exact ones may be
        // `error` off in each coordinate, a point of the surface, a mean of them, as much, so its
        // distance by at most sqrt(3) < 1.75 times that: only a place lower by more is broken.
        let doubt = 1.75 * surface.error * (1.0 + gamma(4));
        if least.is_some_and(|(d, _)| goal.side * d < goal.least - doubt) {
            answer = Answer::Broken;
            break;
        }
        if exam.clear {
            answer = match work.on_its_side(&proved, &links, &faces)? {
                Some(true) => Answer::Kept,
                Some(false) => Answer::Broken,
                None => Answer::Unproven(Why::Side),
            };
            break;
        }
    }
    Ok(Clearance {
        answer,
        least,
        cells,
    })
}

#[cfg(test)]
mod tests;
