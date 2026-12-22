//! A lofted sheet kept between two of the sections it runs through: each wall's surface cut back,
//! exactly, to the lines of its surface those two sections lie along. A loft skins its sections
//! as lines of one parameter of each wall's surface (a spline face, untrimmed), so the piece
//! between two of them is that surface's patch between the two parameter values, by knot
//! insertion (the kernel's `extract_patch`): the same surface point for point, never refitted.
//! Ops finds the two parameter values from points of the sections and checks them. A flat wall,
//! which the loft holds as a plane trimmed to it, is first made the spline surface its edges bound
//! again (the kernel's `face_spline_sheet`), and its part is a plane as the wall was.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use solidcore::geom::tol::ZONE_TOL_3D;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::geom::Rectangle;
use solidcore::nurbs::srf_basic::{Direction, Surface as NurbSurface};
use solidcore::nurbs::srf_tool::p1::{extract_iso_crv, extract_patch};
use solidcore::sweep::skin_flat_walls::flat_walls_as_planes;
use solidcore::topology::brep::sheet::face_spline_sheet;
use solidcore_record::brep::{Brep, Shell, Surface};

use crate::body::Body;
use crate::error::status;
use crate::eval_surface::ExactSurface;
use crate::measure::point_distance;
use crate::session::{read_body, run};
use crate::surface::{record, sheet_starting};
use crate::surface_cvs::{kernel_surface, untrimmed_face};
use crate::{Error, Result};

/// The fewest points of each section that must lie on a wall for its parameter line to be read.
const MIN_POINTS_ON_WALL: usize = 2;

/// The steps along each piece of a section it is first read by.
const FIRST_STEPS: usize = 8;

/// A section is read by steps half as long while a wall holds too few of its points, up to this
/// many steps along a piece, and points of one section.
const MAX_SECTION_POINTS: usize = 1 << 16;

/// How far a section's line may stray from one parameter value, as a fraction of the wall's
/// parameter range, and still be that parameter line.
const SAME_LINE: f64 = 1e-6;

/// The walls of the lofted sheet `sheet` cut back to the part between the sections `keep[0]` and
/// `keep[1]` of the `count` it runs through, in the order it runs through them (or the reverse).
/// `sample(i, n)` gives points along section `i` by `n` steps along each of its pieces, in the
/// sheet's space: a loft may cut one piece into many walls (it halves the pieces of a section
/// with fewer than another), so a section is read by finer steps until each wall holds enough of
/// its points.
///
/// A loft may pass one place more than once (a ring ends on its first section, a loft may run out
/// and back), so a section's line is not told by where the section is alone: where a wall has
/// several lines there, every section is read, and each takes the line its place in the order
/// leaves it. A part the order does not settle is refused.
///
/// The result lists one one-face sheet per face of `sheet`, in its face order, each on its
/// face's side (the side the shell uses it from); a wall the cut leaves whole is that wall again.
///
/// # Errors
/// [`Error::Argument`] for fewer than two points in a section, or points that are not finite;
/// [`Error::Unsupported`] for a wall that is neither one untrimmed spline face nor a flat one of
/// three or four edges, a section that does
/// not lie on a wall along one line of its surface, two sections on the same line, both
/// sections not along the same direction of a wall's surface, or sections whose order does not
/// say which of several lines is theirs; the kernel's refusals of the patch otherwise.
pub fn relimit_between_sections(
    sheet: &Brep,
    count: usize,
    keep: [usize; 2],
    sample: &dyn Fn(usize, usize) -> Vec<[f64; 3]>,
) -> Result<Vec<Brep>> {
    if keep.iter().any(|&i| i >= count) {
        return Err(Error::Argument);
    }
    let forward = |face: usize| {
        sheet.shells.iter().find_map(|s| match s {
            Shell::Faces { faces, .. } => faces
                .iter()
                .find(|u| usize::try_from(u.face).is_ok_and(|i| i == face))
                .map(|u| u.forward),
            _ => None,
        })
    };
    let mut out = Vec::new();
    let sections = Sections {
        count,
        sample,
        read: RefCell::new(BTreeMap::new()),
    };
    for (i, face) in sheet.faces.iter().enumerate() {
        let flat = match face.surface {
            Surface::Plane { .. } => Some(flat_wall(sheet, i)?),
            _ => None,
        };
        let face = match flat.as_ref().map(|wall| wall.faces.as_slice()) {
            Some([one]) => one,
            Some(_) => return Err(Error::Exception),
            None => face,
        };
        let ((u_knots, v_knots), net) =
            untrimmed_face(face).map_err(|_| Error::Unsupported(NOT_A_WALL))?;
        let wall = Wall {
            eval: ExactSurface::new(&face.surface)
                .map_err(|_| Error::Unsupported("a loft wall whose surface cannot be evaluated"))?,
            domain: face.domain,
            hull: net.hull_box(),
            whole: kernel_surface(u_knots, v_knots, net)?,
            accept: on_wall_within(sheet),
        };
        let (held, [a, b]) = wall.kept(&sections, keep)?;
        let (lo, hi) = (a.min(b), a.max(b));
        let [[u0, u1], [v0, v1]] = face.domain;
        let rect = if held == 0 {
            Rectangle {
                ul: lo,
                ur: hi,
                vb: v0,
                vt: v1,
            }
        } else {
            Rectangle {
                ul: u0,
                ur: u1,
                vb: lo,
                vt: hi,
            }
        };
        let made = record(run("loft_relimit::relimit_between_sections", |k| {
            let patch = extract_patch(&wall.whole, rect)?;
            let made = sheet_starting(k, BSplineSurface::from_gw_nurb(&patch), None)?;
            Ok(match made {
                Ok(mut part) if flat.is_some() => {
                    let faces = part.face_list().to_vec();
                    flat_walls_as_planes(k, &mut part, &faces)?;
                    Ok(part)
                }
                made => made,
            })
        }))?;
        out.push(on_side(made, forward(i).unwrap_or(true)));
    }
    Ok(out)
}

/// The flat wall `face` of `sheet` as a sheet on the spline surface its edges bound, facing its
/// way: the surface the loft skinned there, where its sections cross the wall straight.
fn flat_wall(sheet: &Brep, face: usize) -> Result<Brep> {
    let (body, order) = Body::from_record(sheet, true)?;
    let id = *order.faces.get(face).ok_or(Error::Exception)?;
    let wall = read_body("loft_relimit::flat_wall", &body, |k, b| {
        Ok(face_spline_sheet(k, b, id).map_err(status))
    })?
    .map_err(|e| match e {
        Error::Unsupported(_) => Error::Unsupported(NOT_A_FLAT_WALL),
        e if e.is_cancelled() || matches!(e, Error::OutOfFuel { .. } | Error::Internal(_)) => e,
        _ => Error::Unsupported(NOT_A_SPLINE_AGAIN),
    })?
    .ok_or(Error::Exception)?;
    Ok(Body::new(wall).to_record()?.0)
}

/// How near a point must be to a wall of `sheet` to be on it.
// The sheet's tolerance scaled, not geometry.
#[allow(clippy::float_arithmetic)]
fn on_wall_within(sheet: &Brep) -> f64 {
    sheet.tolerance.max(1e-7) * 10.0
}

/// The refusal of a face that is no loft wall.
const NOT_A_WALL: &str = "a loft wall that is not one untrimmed spline face";

/// The refusal of a flat face whose edges do not bound one spline surface.
const NOT_A_FLAT_WALL: &str = "a flat loft wall that does not have three or four edges";

/// The refusal of a flat wall the kernel fails to make a spline surface.
const NOT_A_SPLINE_AGAIN: &str = "a flat loft wall that could not be made a spline surface to cut";

/// The refusal of a section that is no line of a wall.
const NOT_ALONG: &str = "a section that does not lie on a loft wall along one line of its surface";

/// The refusal of a section on several lines of a wall, none of them settled by the order.
const NOT_TOLD_APART: &str =
    "sections that lie on more than one line of a loft wall, in an order that does not say which";

/// A section's points.
type Points = Rc<Vec<[f64; 3]>>;

/// The sections' points, read once for each number of steps.
struct Sections<'a> {
    count: usize,
    sample: &'a dyn Fn(usize, usize) -> Vec<[f64; 3]>,
    read: RefCell<BTreeMap<(usize, usize), Points>>,
}

impl Sections<'_> {
    /// Section `i`'s points by `steps` steps along each piece of it.
    fn points(&self, i: usize, steps: usize) -> Result<Points> {
        if let Some(known) = self.read.borrow().get(&(i, steps)) {
            return Ok(Rc::clone(known));
        }
        let pts = (self.sample)(i, steps);
        if pts.len() < MIN_POINTS_ON_WALL || pts.iter().flatten().any(|c| !c.is_finite()) {
            return Err(Error::Argument);
        }
        let pts = Rc::new(pts);
        self.read.borrow_mut().insert((i, steps), Rc::clone(&pts));
        Ok(pts)
    }
}

/// A section's point on a wall, with its parameters there.
type OnWall = ([f64; 2], [f64; 3]);

/// The parameter lines of a wall a section lies along.
struct Lines {
    /// The parameter they hold fixed (0: u, 1: v).
    held: usize,
    /// Its values, increasing, one at least.
    at: Vec<f64>,
    /// The section's points on the wall.
    on: Vec<OnWall>,
}

/// One wall of the loft.
struct Wall {
    eval: ExactSurface,
    domain: [[f64; 2]; 2],
    /// The box of its control net.
    hull: Option<[[f64; 3]; 2]>,
    whole: NurbSurface,
    /// How near a point must be to be on the wall.
    accept: f64,
}

/// `x`, or the end of `[lo, hi]` it is past.
fn held_in(x: f64, [lo, hi]: [f64; 2]) -> f64 {
    x.max(lo).min(hi)
}

impl Wall {
    /// The range of u (0) or v (1).
    fn range(&self, axis: usize) -> [f64; 2] {
        let [u, v] = self.domain;
        if axis == 0 {
            u
        } else {
            v
        }
    }

    /// The parameter the sections `keep` hold fixed on the wall, and its value at each.
    fn kept(&self, sections: &Sections<'_>, keep: [usize; 2]) -> Result<(usize, [f64; 2])> {
        let [a, b] = [
            self.lines(sections, keep[0])?,
            self.lines(sections, keep[1])?,
        ];
        if a.held != b.held {
            return Err(Error::Unsupported(
                "two sections that run across a loft wall in different directions",
            ));
        }
        let at = match (a.at.as_slice(), b.at.as_slice()) {
            (&[from], &[to]) => [from, to],
            _ => self.in_order(sections, keep, a.held)?,
        };
        if self.lies_along(&a.on, a.held, at[1]) && self.one_line(at, a.held) {
            return Err(Error::Unsupported(
                "two sections on the same line of a loft wall",
            ));
        }
        Ok((a.held, at))
    }

    /// Whether two values of the parameter `held` are one line for its range, not two places the
    /// wall passes: the part between them has no width.
    // A share of the parameter range, not geometry.
    #[allow(clippy::float_arithmetic)]
    fn one_line(&self, [a, b]: [f64; 2], held: usize) -> bool {
        let [lo, hi] = self.range(held);
        (a - b).abs() <= SAME_LINE * (hi - lo)
    }

    /// The lines of the sections `keep`, told by the order all sections come in along the wall:
    /// the loft starts at its first section and ends at its last, at the two ends of the wall, and
    /// passes the others in turn, one way or the other.
    fn in_order(&self, sections: &Sections<'_>, keep: [usize; 2], held: usize) -> Result<[f64; 2]> {
        let mut all = Vec::new();
        for i in 0..sections.count {
            let lines = self.lines(sections, i)?;
            if lines.held != held {
                return Err(Error::Unsupported(NOT_TOLD_APART));
            }
            all.push(lines.at);
        }
        let ends = self.range(held);
        let one_way = settled(&all, ends, keep);
        all.reverse();
        let other_way = settled(&all, ends, keep.map(|i| sections.count - 1 - i));
        match (one_way, other_way) {
            (Order::Told(at), Order::None) | (Order::None, Order::Told(at)) => Ok(at),
            (Order::Told(a), Order::Told(b)) if a == b => Ok(a),
            _ => Err(Error::Unsupported(NOT_TOLD_APART)),
        }
    }

    /// The lines section `i` lies along, read by finer and finer steps while the wall holds too
    /// few of its points.
    fn lines(&self, sections: &Sections<'_>, i: usize) -> Result<Lines> {
        let mut steps = FIRST_STEPS;
        loop {
            let pts = sections.points(i, steps)?;
            if let Some(lines) = self.section_lines(&pts)? {
                return Ok(lines);
            }
            let finer = steps.saturating_mul(2);
            if finer > MAX_SECTION_POINTS || pts.len().saturating_mul(2) > MAX_SECTION_POINTS {
                return Err(Error::Unsupported(NOT_ALONG));
            }
            steps = finer;
        }
    }

    /// Whether the section's points `on` lie on the line that holds the parameter `held` at `at`,
    /// within the kernel's zone tolerance: a length, whatever the wall's size.
    fn lies_along(&self, on: &[OnWall], held: usize, at: f64) -> bool {
        self.strays_at_most(on, held, at, ZONE_TOL_3D)
    }

    fn strays_at_most(&self, on: &[OnWall], held: usize, at: f64, most: f64) -> bool {
        on.iter().all(|&(uv, p)| {
            let uv = if held == 0 { [at, uv[1]] } else { [uv[0], at] };
            self.eval
                .point(uv)
                .and_then(|q| point_distance(q.into(), p).ok())
                .is_some_and(|d| d.value <= most)
        })
    }

    fn inside(&self, uv: [f64; 2]) -> bool {
        // Bookkeeping of parameters against the face's box, no geometry.
        #[allow(clippy::float_arithmetic)]
        uv.iter().zip(self.domain).all(|(&x, [lo, hi])| {
            let pad = SAME_LINE * (hi - lo);
            x >= lo - pad && x <= hi + pad
        })
    }

    /// Where the points `pts` of a section lie on the wall, each from `near` when given.
    // How near a point must be to the box is the sheet's tolerance scaled, not geometry.
    #[allow(clippy::float_arithmetic)]
    fn on_wall(
        &self,
        pts: &[[f64; 3]],
        near: &dyn Fn(usize) -> Option<[f64; 2]>,
    ) -> Vec<(usize, OnWall)> {
        let close = |p: &[f64; 3]| {
            self.hull.is_none_or(|[min, max]| {
                p.iter()
                    .zip(min.iter().zip(max))
                    .all(|(x, (lo, hi))| *x >= lo - self.accept && *x <= hi + self.accept)
            })
        };
        pts.iter()
            .enumerate()
            .filter(|(_, p)| close(p))
            .filter_map(|(i, p)| {
                let uv = self.eval.project((*p).into(), near(i), self.accept)?;
                self.inside(uv).then_some((i, (uv, *p)))
            })
            .collect()
    }

    /// The parameter the points `on` hold fixed, when they hold one and not the other: `Err` with
    /// whether both move.
    // Bookkeeping of the kernel's projected parameters against the face's box: no geometric
    // quantity of the body is computed here.
    #[allow(clippy::float_arithmetic)]
    fn held(&self, on: &[(usize, OnWall)]) -> std::result::Result<usize, bool> {
        let moves = |axis: usize| {
            let [lo, hi] = self.range(axis);
            let (min, max) = on
                .iter()
                .map(|&(_, ([u, v], _))| if axis == 0 { u } else { v })
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
                    (a.min(x), b.max(x))
                });
            max - min > SAME_LINE * (hi - lo)
        };
        match (moves(0), moves(1)) {
            (false, true) => Ok(0),
            (true, false) => Ok(1),
            (both, _) => Err(both),
        }
    }

    /// The lines of the wall the points `pts` of one section lie along: `None` when fewer than
    /// [`MIN_POINTS_ON_WALL`] places of them lie on it. A line that is an end of the wall within
    /// the kernel's zone tolerance is that end.
    ///
    /// # Errors
    /// [`Error::Unsupported`] for points on the wall that stray from one value of both parameters
    /// by more than [`SAME_LINE`] of its range.
    fn section_lines(&self, pts: &[[f64; 3]]) -> Result<Option<Lines>> {
        let mut on = self.on_wall(pts, &|_| None);
        if on.len() < MIN_POINTS_ON_WALL {
            return Ok(None);
        }
        let held = match self.held(&on) {
            Ok(held) => held,
            // one point, met more than once
            Err(false) => return Ok(None),
            // Where the wall passes the section more than once its points may have been met on
            // different passes: all of them again from the first one's.
            Err(true) => {
                let first = on.first().map(|(_, (uv, _))| *uv).unwrap_or_default();
                let mut again = None;
                for held in [0, 1] {
                    let start = |i: usize| {
                        on.iter().find(|(j, _)| *j == i).map(|(_, (uv, _))| {
                            if held == 0 {
                                [first[0], uv[1]]
                            } else {
                                [uv[0], first[1]]
                            }
                        })
                    };
                    let met = self.on_wall(pts, &start);
                    if met.len() == on.len() && self.held(&met) == Ok(held) {
                        again = Some((held, met));
                        break;
                    }
                }
                // more points of it stray no less
                let (held, met) = again.ok_or(Error::Unsupported(NOT_ALONG))?;
                on = met;
                held
            }
        };
        let on: Vec<OnWall> = on.into_iter().map(|(_, on)| on).collect();
        let at = self.passes(&on, held)?;
        if at.is_empty() {
            return Err(Error::Unsupported(NOT_ALONG));
        }
        Ok(Some(Lines { held, at, on }))
    }

    /// Every value of the parameter `held` whose line the points `on` of a section lie along,
    /// increasing: the places the line across them passes its first point, by the kernel, that
    /// hold the others too.
    fn passes(&self, on: &[OnWall], held: usize) -> Result<Vec<f64>> {
        let Some(&(uv, p)) = on.first() else {
            return Ok(Vec::new());
        };
        let [lo, hi] = self.range(held);
        let (across, along) = if held == 0 {
            (held_in(uv[1], self.range(1)), Direction::U)
        } else {
            (held_in(uv[0], self.range(0)), Direction::V)
        };
        let places = run("loft_relimit::passes", |_| {
            extract_iso_crv(&self.whole, across, along)?
                .places_near(solidcore::Vec3::new(p[0], p[1], p[2]), self.accept)
        })?;
        let mut at: Vec<f64> = Vec::new();
        for t in places {
            if !self.strays_at_most(on, held, t, self.accept) {
                continue;
            }
            let end = [lo, hi]
                .into_iter()
                .find(|&end| self.one_line([t, end], held) && self.lies_along(on, held, end));
            let t = end.unwrap_or_else(|| held_in(t, [lo, hi]));
            if at.last() != Some(&t) {
                at.push(t);
            }
        }
        Ok(at)
    }
}

/// What the order of the sections says of the lines of two of them.
enum Order {
    /// Their lines.
    Told([f64; 2]),
    /// More than one line fits one of them.
    Open,
    /// The sections do not come in this order.
    None,
}

/// The lines of the sections `keep` when all of them come in increasing order along the wall,
/// from the one end of its range `ends` to the other: `lines[i]` are the lines section `i` may lie
/// along, increasing. Taking for each section the first line past the one before it, and then the
/// last line short of the one after it, gives the least and the greatest line each can have;
/// where the two are one, that is its line.
fn settled(lines: &[Vec<f64>], [lo, hi]: [f64; 2], keep: [usize; 2]) -> Order {
    let last = lines.len().saturating_sub(1);
    let fits = |i: usize, t: f64| (i != 0 || t == lo) && (i != last || t == hi);
    let mut least: Vec<f64> = Vec::new();
    for (i, at) in lines.iter().enumerate() {
        let past = least.last().copied();
        let next = at
            .iter()
            .copied()
            .find(|&t| fits(i, t) && past.is_none_or(|p| t > p));
        let Some(t) = next else { return Order::None };
        least.push(t);
    }
    let mut greatest: Vec<f64> = Vec::new();
    for (i, at) in lines.iter().enumerate().rev() {
        let short = greatest.last().copied();
        let next = at
            .iter()
            .rev()
            .copied()
            .find(|&t| fits(i, t) && short.is_none_or(|p| t < p));
        let Some(t) = next else { return Order::None };
        greatest.push(t);
    }
    greatest.reverse();
    let line = |i: usize| match (least.get(i), greatest.get(i)) {
        (Some(a), Some(b)) if a == b => Some(*a),
        _ => None,
    };
    match keep.map(line) {
        [Some(a), Some(b)] => Order::Told([a, b]),
        _ => Order::Open,
    }
}

/// The one face of `sheet` used from its natural side (`forward`) or the other.
fn on_side(mut sheet: Brep, forward: bool) -> Brep {
    for shell in &mut sheet.shells {
        if let Shell::Faces { faces, .. } = shell {
            for used in faces {
                used.forward = forward;
            }
        }
    }
    sheet
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::surface::ruled;
    use crate::surface_cvs::control_net;
    use solidcore_record::brep::Curve;

    /// A cubic from x = 0 to 9 at height `y`, bulging in z.
    fn cubic(y: f64) -> Curve {
        Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: vec![[0.0, y, 0.0], [3.0, y, 2.0], [6.0, y, -1.0], [9.0, y, 0.0]],
        }
    }

    /// Points along the ruled sheet's line at height `y` (every point of it is the cubic's
    /// at that height, the sheet being ruled straight along y).
    fn across(y: f64) -> Vec<[f64; 3]> {
        across_by(8, y)
    }

    /// [`across`] by `n` steps.
    fn across_by(n: usize, y: f64) -> Vec<[f64; 3]> {
        let n = u32::try_from(n).unwrap();
        (0..=n)
            .map(|k| {
                let t = f64::from(k) / f64::from(n);
                let s = 1.0 - t;
                // the cubic's Bernstein form at t
                let x = 3.0 * s * s * t * 3.0 + 3.0 * s * t * t * 6.0 + t * t * t * 9.0;
                let z = 6.0 * s * s * t - 3.0 * s * t * t;
                [x, y, z]
            })
            .collect()
    }

    /// `sheet` kept between the two sections `sample` gives by a number of steps.
    fn between(sheet: &Brep, sample: &dyn Fn(usize) -> [Vec<[f64; 3]>; 2]) -> Result<Vec<Brep>> {
        relimit_between_sections(sheet, 2, [0, 1], &|i, n| sample(n)[i].clone())
    }

    /// The order of the sections settles which line is whose where the loft passes a section more
    /// than once: a ring's two ends, a run out and back; and says so where it does not.
    #[test]
    fn the_sections_order_tells_their_lines_apart() {
        let told = |lines: &[&[f64]], keep| {
            let lines: Vec<Vec<f64>> = lines.iter().map(|l| l.to_vec()).collect();
            match settled(&lines, [0.0, 1.0], keep) {
                Order::Told(at) => Some(at),
                Order::Open | Order::None => None,
            }
        };
        let ring: [&[f64]; 5] = [&[0.0, 1.0], &[0.2], &[0.5], &[0.8], &[0.0, 1.0]];
        assert_eq!(told(&ring, [3, 4]), Some([0.8, 1.0]));
        assert_eq!(told(&ring, [0, 1]), Some([0.0, 0.2]));
        let back: [&[f64]; 5] = [&[0.0], &[0.2, 0.7], &[0.5], &[0.2, 0.7], &[1.0]];
        assert_eq!(told(&back, [1, 4]), Some([0.2, 1.0]));
        assert_eq!(told(&back, [3, 4]), Some([0.7, 1.0]));
        // Out of order, and two lines free for one section.
        assert_eq!(told(&[&[0.0], &[0.6], &[0.3], &[1.0]], [0, 1]), None);
        assert_eq!(told(&[&[0.0], &[0.3, 0.6], &[1.0]], [0, 1]), None);
        assert_eq!(
            told(&[&[0.0], &[0.3, 0.6], &[1.0]], [0, 2]),
            Some([0.0, 1.0])
        );
    }

    /// The sheet ruled between the cubic at y = 0 and at y = 8, kept between its lines at y = 2
    /// and y = 6: the same cubic net, its rows now at exactly 2 and 6 (the ruled sheet is linear
    /// across, so the patch's two rows are its lines there, by knot insertion), on the side the
    /// shell used.
    #[test]
    fn a_ruled_sheet_kept_between_two_of_its_lines_is_its_patch_between_them() {
        let sheet = ruled(&cubic(0.0), &cubic(8.0), false).unwrap();
        let kept = between(&sheet, &|n| [across_by(n, 6.0), across_by(n, 2.0)]).unwrap();
        let [one] = kept.as_slice() else {
            panic!("one wall, one sheet")
        };
        let net = control_net(one).unwrap();
        let ys: Vec<f64> = net.points.iter().map(|p| p[1]).collect();
        let (min, max) = ys
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
                (a.min(*y), b.max(*y))
            });
        assert!(
            (min - 2.0).abs() < 1e-9 && (max - 6.0).abs() < 1e-9,
            "rows at {min} and {max}"
        );
        let xs: Vec<[f64; 3]> = net
            .points
            .iter()
            .filter(|p| (p[1] - 2.0).abs() < 1e-9)
            .copied()
            .collect();
        let want = [
            [0.0, 2.0, 0.0],
            [3.0, 2.0, 2.0],
            [6.0, 2.0, -1.0],
            [9.0, 2.0, 0.0],
        ];
        assert_eq!(xs.len(), 4, "{xs:?}");
        for (got, want) in xs.iter().zip(want) {
            assert!(
                got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9),
                "{got:?} vs {want:?}"
            );
        }
    }

    /// Two sections on one line, or one off the sheet, are refused by name.
    #[test]
    fn sections_that_do_not_bound_a_part_are_refused() {
        let sheet = ruled(&cubic(0.0), &cubic(8.0), false).unwrap();
        let line = across(3.0);
        assert!(matches!(
            between(&sheet, &|_| [line.clone(), line.clone()]),
            Err(Error::Unsupported(_))
        ));
        let off: Vec<[f64; 3]> = across(3.0)
            .iter()
            .map(|p| [p[0], p[1], p[2] + 5.0])
            .collect();
        assert!(matches!(
            between(&sheet, &|_| [line.clone(), off.clone()]),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            between(&sheet, &|_| [line[..1].to_vec(), off.clone()]),
            Err(Error::Argument)
        ));
    }

    /// Lines a hundredth of a millimetre from an end of a sheet 80 m long, and a hundredth apart:
    /// under a millionth of its range, but a thousand times the kernel's zone tolerance, so each
    /// is cut where it is and not at the end, nor taken for one line.
    #[test]
    fn lines_close_together_on_a_long_sheet_are_cut_where_they_are() {
        let sheet = ruled(&cubic(0.0), &cubic(80_000.0), false).unwrap();
        for (from, to) in [(0.01, 40_000.0), (0.01, 0.02)] {
            let kept = between(&sheet, &|n| [across_by(n, from), across_by(n, to)]).unwrap();
            let net = control_net(&kept[0]).unwrap();
            let ys = net.points.iter().map(|p| p[1]);
            let (min, max) = ys.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
                (a.min(y), b.max(y))
            });
            assert!(
                (min - from).abs() < 1e-6 && (max - to).abs() < 1e-6,
                "rows at {min} and {max}, not {from} and {to}"
            );
        }
    }

    /// Points on only a hundredth of the sheet at the first steps: the sections are read by
    /// finer steps until the sheet holds enough of them.
    #[test]
    fn a_section_with_few_points_on_a_wall_is_read_by_finer_steps() {
        let sheet = ruled(&cubic(0.0), &cubic(8.0), false).unwrap();
        // The section runs on far past this sheet, which holds a hundredth of its steps.
        let long = |n: usize, y: f64| -> Vec<[f64; 3]> {
            (0..=n)
                .map(|k| match k * 800 / n {
                    0 => [0.0, y, 0.0],
                    j if j <= 8 => across(y)[j],
                    j => [9.0 + f64::from(u32::try_from(j).unwrap()), y, 0.0],
                })
                .collect()
        };
        assert_eq!(long(8, 2.0).iter().filter(|p| p[0] <= 9.0).count(), 1);
        let kept = between(&sheet, &|n| [long(n, 2.0), long(n, 6.0)]).unwrap();
        assert_eq!(kept.len(), 1);
    }
}
