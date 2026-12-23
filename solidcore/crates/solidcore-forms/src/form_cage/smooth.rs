//! Smooth and Even out: points of a cage step toward the average of their neighbours along the
//! cage edges (the neighbour average, also called umbrella or Laplacian smoothing). A point on a
//! rim or on a crease slides along it as it is given, toward the middle of its two neighbours
//! on it, and a corner stays.

use super::projection::bounded;
use super::{bad, unit, MAX_FACES, MAX_POINTS};
use solidcore_kernel::{Result, Vec3};
use std::collections::{BTreeMap, BTreeSet};

/// The most iterations one call runs.
const MAX_ITERATIONS: usize = 100;
/// The most levels of a refined cage one call takes: a Form refines four times at most.
const MAX_LEVELS: usize = 5;
/// The most face corners one level may have: eight per face of the largest cage.
const MAX_CORNERS: usize = 8 * MAX_FACES;
/// The most work of all iterations together: one for each neighbour (one point read) and one
/// for each face corner (two reads) that an interior point looks at in an iteration. The
/// largest quad cage counts 59 168 000 in 100 iterations of Even out; only cages of faces with
/// many more points reach the budget. A point on a rim or crease counts nothing: it looks up
/// its place on the given rim.
const MAX_WORK: usize = 100_000_000;
/// A point has moved when it ends farther than this from where it began.
const MOVED: f64 = 1e-9;
/// The cosine of 75 degrees. Where a rim or crease turns by more, it has a corner: a point of a
/// hexagon (60 degrees, a coarse round rim) is none, a point of a square (90) is one. Slide takes
/// the same turn for the end of a curve through a point.
pub(super) const CORNER: f64 = 0.258_819_045_102_520_74;

/// Which part of the step toward the neighbours' average an interior point takes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Smoothing {
    /// All of it: bumps and waves go, and a curved region shrinks.
    Smooth,
    /// The part square to the cage normal at the point (the unit sum of the area normals of
    /// its faces): the spacing evens out, and the point leaves the surface only to second
    /// order in the step.
    EvenOut,
}

/// One level of a cage, and the points that find their neighbours in it. An unrefined cage is
/// one level.
#[derive(Clone, Copy)]
pub struct SmoothLevel<'a> {
    /// The corners of each face of the level.
    pub faces: &'a [Vec<usize>],
    /// Edges of the level with a crease, in either direction.
    pub creased_edges: &'a [[usize; 2]],
    /// Points that may move, each with a weight from 0 to 1 that scales the strength.
    pub moving: &'a [(usize, f64)],
}

/// An interior point that moves: its neighbours, and its faces for the normal of Even out.
struct Site<'a> {
    id: usize,
    reach: f64,
    ring: Vec<usize>,
    faces: Vec<&'a [usize]>,
}

/// A stretch of a rim or crease whose points slide on it.
#[derive(Default)]
struct Run {
    /// Its points in order, each with its reach and how far along `line` it is now. An open
    /// run begins and ends with a point that stays, at reach 0; a closed run is a whole rim.
    points: Vec<(usize, f64, f64)>,
    /// The rim or crease as given: the place of each point with the length up to it, and for a
    /// closed run the first point once more at the end.
    line: Vec<(f64, Vec3)>,
}

impl Run {
    /// One iteration: each point steps toward the middle of its two neighbours on the run,
    /// measured along the line, all from where they were before.
    fn slide(&mut self) {
        let total = self.line.last().map_or(0.0, |&(length, _)| length);
        let along: Vec<f64> = self.points.iter().map(|&(_, _, along)| along).collect();
        // Around a closed run, the neighbours of its first and its last point lie across its
        // start. The ends of an open run have no reach.
        let back = along.last().map(|last| last - total);
        let ahead = along.first().map(|first| first + total);
        let beside = back
            .iter()
            .chain(&along)
            .zip(along.iter().skip(1).chain(&ahead));
        for ((_, reach, along), (back, ahead)) in self.points.iter_mut().zip(beside) {
            *along += *reach * ((back + ahead) / 2.0 - *along);
        }
    }

    /// The place this far along the given line. A closed run goes around.
    fn place(&self, mut along: f64) -> Option<Vec3> {
        if self.line.len() > self.points.len() {
            // A rim in one place has no length to go around.
            along = along.rem_euclid(self.line.last()?.0.max(f64::MIN_POSITIVE));
        }
        // From the last point at or before that length, which is never below 0, toward the
        // next, which lies beyond it.
        let begun = self.line.partition_point(|&(length, _)| length <= along);
        let &(start, from) = self.line.get(begun.saturating_sub(1))?;
        let Some(&(end, to)) = self.line.get(begun) else {
            return Some(from);
        };
        Some(from + (to - from) * ((along - start) / (end - start)))
    }
}

/// Where the point `id` is.
fn at(points: &[Vec3], id: usize) -> Result<Vec3> {
    let point = points.get(id).copied();
    point.ok_or_else(|| bad("invalid smoothing point"))
}

/// Each edge of a level, and whether it is sharp: on a rim (not shared by two faces) or creased.
fn sharp_edges(level: &SmoothLevel<'_>, count: usize) -> Result<BTreeMap<[usize; 2], bool>> {
    // A level has no more edges than face corners, and so no more creases.
    if level.faces.len() > MAX_FACES || level.creased_edges.len() > MAX_CORNERS {
        return Err(bad("smoothing cage budget exceeded"));
    }
    let mut uses = BTreeMap::new();
    let mut corners = 0_usize;
    for face in level.faces {
        corners = corners.saturating_add(face.len());
        if face.len() < 3 || corners > MAX_CORNERS {
            return Err(bad(
                "smoothing needs faces of three or more points within the cage budget",
            ));
        }
        for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
            if a == b || a >= count || b >= count {
                return Err(bad("invalid smoothing face"));
            }
            *uses.entry([a.min(b), a.max(b)]).or_insert(0_usize) += 1;
        }
    }
    let creased: BTreeSet<_> = level
        .creased_edges
        .iter()
        .map(|&[a, b]| [a.min(b), a.max(b)])
        .collect();
    Ok(uses
        .into_iter()
        .map(|(edge, faces)| (edge, faces != 2 || creased.contains(&edge)))
        .collect())
}

/// Move the `moving` points of each level `iterations` times by `strength` times their weight
/// toward the average of their neighbours, every step from the positions of the step before.
///
/// A point's neighbours are the other ends of its edges in the faces of its level. With no
/// sharp edge it is interior and steps as `mode` says. With two sharp edges and others besides,
/// it slides along the rim or crease they make, in either mode: toward the middle of its two
/// neighbours on it, measured along the straight edges of the rim or crease as it is in the
/// given `points`, and it ends on those edges. So it keeps its place between its neighbours
/// and a bump of the rim cannot grow, whatever the strength and the iterations. A round rim
/// with uneven points loses a little size.
///
/// Where the rim or crease turns by more than 75 degrees at a point in the given `points`,
/// that point is a corner and stays; a point in one place with a neighbour on its rim has no
/// turn there and slides. A point with one sharp edge, three or more, or nothing but sharp
/// edges stays too, and so does, with Even out, an interior point with no cage normal. Points
/// that are not `moving` stay and count as neighbours.
///
/// Returns the points that moved, each with where it ends.
///
/// # Errors
/// Points outside the Form coordinate budget, before or after; a strength outside (0, 1],
/// iterations outside 1..=100, a weight outside 0..=1, a point that is listed twice or is not
/// in the cage, faces of fewer than three points, and cages or work over their budget.
pub fn smooth_points(
    points: &[Vec3],
    levels: &[SmoothLevel<'_>],
    mode: Smoothing,
    strength: f64,
    iterations: usize,
) -> Result<Vec<(usize, Vec3)>> {
    if points.is_empty() || points.len() > MAX_POINTS || points.iter().any(|&point| !bounded(point))
    {
        return Err(bad(
            "smoothing needs finite points within the Form coordinate budget",
        ));
    }
    if strength.is_nan() || strength <= 0.0 || strength > 1.0 {
        return Err(bad("strength must be above 0 and at most 1"));
    }
    if !(1..=MAX_ITERATIONS).contains(&iterations) {
        return Err(bad("iterations must be 1 to 100"));
    }
    if levels.len() > MAX_LEVELS {
        return Err(bad("smoothing cage budget exceeded"));
    }
    let mut listed = BTreeSet::new();
    let mut sites = Vec::new();
    let mut runs = Vec::new();
    for level in levels {
        let mut weights = BTreeMap::new();
        for &(id, weight) in level.moving {
            if !(0.0..=1.0).contains(&weight) {
                return Err(bad("give each point a weight from 0 to 1"));
            }
            if id >= points.len() || !listed.insert(id) {
                return Err(bad(
                    "a point to smooth is not in the cage or is listed twice",
                ));
            }
            weights.insert(id, weight);
        }
        // The other ends of the edges of each moving point, and of the sharp edges of every point.
        let mut neighbours: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut chains: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (&[a, b], &sharp) in &sharp_edges(level, points.len())? {
            for (id, other) in [(a, b), (b, a)] {
                if weights.contains_key(&id) {
                    neighbours.entry(id).or_default().push(other);
                }
                if sharp {
                    chains.entry(id).or_default().push(other);
                }
            }
        }
        let mut around: BTreeMap<usize, Vec<&[usize]>> = BTreeMap::new();
        if mode == Smoothing::EvenOut {
            for face in level.faces {
                for id in face.iter().filter(|id| weights.contains_key(id)) {
                    around.entry(*id).or_default().push(face.as_slice());
                }
            }
        }
        // The points that slide, each with its reach and its two neighbours on the rim or crease.
        let mut sliding = BTreeMap::new();
        for (id, ring) in neighbours {
            let reach = strength * weights.get(&id).copied().unwrap_or(0.0);
            match chains.get(&id).map_or(&[][..], Vec::as_slice) {
                [] => sites.push(Site {
                    id,
                    reach,
                    ring,
                    faces: around.remove(&id).unwrap_or_default(),
                }),
                &[a, b] if ring.len() > 2 => {
                    let here = at(points, id)?;
                    let (before, after) = (here - at(points, a)?, at(points, b)? - here);
                    if before.dot(after) >= CORNER * before.length() * after.length() {
                        sliding.insert(id, (reach, [a, b]));
                    }
                }
                _ => {}
            }
        }
        // A run begins beside a point that stays. What is left then are whole rims, which begin
        // anywhere.
        let open = sliding
            .iter()
            .flat_map(|(&id, &(_, beside))| beside.map(|stop| (Some(stop), id)));
        let mut placed = BTreeSet::new();
        for (stop, first) in open.chain(sliding.keys().map(|&id| (None, id))) {
            if placed.contains(&first) || stop.is_some_and(|stop| sliding.contains_key(&stop)) {
                continue;
            }
            // From the first point on, until a point stays or the rim is around.
            let mut ids: Vec<usize> = stop.into_iter().collect();
            let (mut from, mut id) = (stop, first);
            while let Some(&(_, [a, b])) = sliding.get(&id) {
                if !placed.insert(id) {
                    break;
                }
                ids.push(id);
                (from, id) = (Some(id), if from == Some(a) { b } else { a });
            }
            ids.push(id);
            let mut run = Run::default();
            for id in ids {
                let point = at(points, id)?;
                let length = |&(length, last): &(f64, Vec3)| length + (point - last).length();
                let length = run.line.last().map_or(0.0, length);
                let reach = sliding.get(&id).map_or(0.0, |&(reach, _)| reach);
                run.line.push((length, point));
                run.points.push((id, reach, length));
            }
            if stop.is_none() {
                run.points.pop();
            }
            runs.push(run);
        }
    }
    let mut work = 0_usize;
    for site in &sites {
        let faces = site.faces.iter().map(|face| face.len());
        work = faces.fold(work.saturating_add(site.ring.len()), usize::saturating_add);
    }
    if work.saturating_mul(iterations) > MAX_WORK {
        return Err(bad(
            "smoothing work budget exceeded; select fewer points or iterations",
        ));
    }
    let mut current = points.to_vec();
    let mut next = Vec::new();
    for _ in 0..iterations {
        next.clear();
        for site in &sites {
            next.push((site.id, moved(&current, site, mode)?));
        }
        for run in &mut runs {
            run.slide();
            for &(id, reach, along) in &run.points {
                if reach > 0.0 {
                    next.extend(run.place(along).map(|place| (id, place)));
                }
            }
        }
        for &(id, point) in &next {
            if let Some(place) = current.get_mut(id) {
                *place = point;
            }
        }
    }
    if current.iter().any(|&point| !bounded(point)) {
        return Err(bad("smoothed points exceed the Form coordinate budget"));
    }
    Ok(listed
        .into_iter()
        .filter_map(|id| Some((id, *current.get(id)?, *points.get(id)?)))
        .filter(|&(_, after, before)| (after - before).length() > MOVED)
        .map(|(id, after, _)| (id, after))
        .collect())
}

/// Where one iteration puts the interior point `site`.
fn moved(points: &[Vec3], site: &Site<'_>, mode: Smoothing) -> Result<Vec3> {
    let point = at(points, site.id)?;
    let mut sum = Vec3::ZERO;
    for &id in &site.ring {
        sum += at(points, id)?;
    }
    let mut step = sum / site.ring.len() as f64 - point;
    if mode == Smoothing::EvenOut {
        // Twice the vector area of each face about the point (Newell's sum).
        let mut area = Vec3::ZERO;
        for face in &site.faces {
            for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
                area += (at(points, a)? - point).cross(at(points, b)? - point);
            }
        }
        step = unit(area).map_or(Vec3::ZERO, |normal| step.project_to_plane(normal));
    }
    Ok(point + step * site.reach)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_kernel::math::det;

    /// A flat grid of `columns` by `rows` points, 10 mm apart, numbered row by row from the
    /// origin, and its quads.
    fn grid(columns: usize, rows: usize) -> (Vec<Vec3>, Vec<Vec<usize>>) {
        let points = (0..rows)
            .flat_map(|row| {
                (0..columns)
                    .map(move |column| Vec3::new(10.0 * column as f64, 10.0 * row as f64, 0.0))
            })
            .collect();
        let faces = (0..rows - 1)
            .flat_map(|row| {
                (0..columns - 1).map(move |column| {
                    let first = row * columns + column;
                    vec![first, first + 1, first + columns + 1, first + columns]
                })
            })
            .collect();
        (points, faces)
    }

    /// A tube of `sides` faces about Z, open at both ends: the ring 0..sides at z = 0 and the ring
    /// above it at z = 5, both of radius 20, point `k` of a ring at `k` steps of a full turn.
    fn tube(sides: usize) -> (Vec<Vec3>, Vec<Vec<usize>>) {
        let points = [0.0, 5.0]
            .into_iter()
            .flat_map(|z| (0..sides).map(move |k| on_ring(k as f64 / sides as f64, z)))
            .collect();
        let faces = (0..sides)
            .map(|side| {
                vec![
                    side,
                    (side + 1) % sides,
                    sides + (side + 1) % sides,
                    sides + side,
                ]
            })
            .collect();
        (points, faces)
    }

    /// The point of the ring of radius 20 at height `z`, `turns` of a full turn from +X.
    fn on_ring(turns: f64, z: f64) -> Vec3 {
        let angle = std::f64::consts::TAU * turns;
        Vec3::new(20.0 * det::cos(angle), 20.0 * det::sin(angle), z)
    }

    /// `points` after a call that returned `moved`.
    fn after(points: &[Vec3], moved: &[(usize, Vec3)]) -> Vec<Vec3> {
        let mut points = points.to_vec();
        for &(id, to) in moved {
            points[id] = to;
        }
        points
    }

    /// The cage after one level has run, every listed point at weight 1.
    fn one(
        points: &[Vec3],
        faces: &[Vec<usize>],
        creased: &[[usize; 2]],
        moving: &[usize],
        mode: Smoothing,
        strength: f64,
        iterations: usize,
    ) -> Vec<Vec3> {
        let moving: Vec<_> = moving.iter().map(|&id| (id, 1.0)).collect();
        let level = SmoothLevel {
            faces,
            creased_edges: creased,
            moving: &moving,
        };
        after(
            points,
            &smooth_points(points, &[level], mode, strength, iterations).unwrap(),
        )
    }

    /// How far `point` lies from the closed line through `line`, and how far along the line
    /// the nearest place on it is.
    fn on_line(line: &[Vec3], point: Vec3) -> (f64, f64) {
        let (mut before, mut nearest) = (0.0, (f64::INFINITY, 0.0));
        for (k, &from) in line.iter().enumerate() {
            let edge = line[(k + 1) % line.len()] - from;
            let part = ((point - from).dot(edge) / edge.length_squared()).clamp(0.0, 1.0);
            let off = (point - from - edge * part).length();
            if off < nearest.0 {
                nearest = (off, before + edge.length() * part);
            }
            before += edge.length();
        }
        nearest
    }

    fn close(actual: Vec3, expected: [f64; 3]) {
        assert!(
            (actual - Vec3::from_array(expected)).length() < 1e-12,
            "{actual:?} is not {expected:?}"
        );
    }

    #[test]
    fn a_lifted_point_steps_toward_the_average_of_its_neighbours() {
        let (mut points, faces) = grid(3, 3);
        points[4].z = 6.0;
        // The neighbours 1, 3, 5 and 7 average to (10, 10, 0).
        close(
            one(&points, &faces, &[], &[4], Smoothing::Smooth, 1.0, 1)[4],
            [10.0, 10.0, 0.0],
        );
        close(
            one(&points, &faces, &[], &[4], Smoothing::Smooth, 0.5, 1)[4],
            [10.0, 10.0, 3.0],
        );
        close(
            one(&points, &faces, &[], &[4], Smoothing::Smooth, 0.5, 2)[4],
            [10.0, 10.0, 1.5],
        );
        // The weight scales the strength, and only the point that moved comes back.
        let level = SmoothLevel {
            faces: &faces,
            creased_edges: &[],
            moving: &[(4, 0.5), (0, 1.0), (1, 1.0)],
        };
        assert_eq!(
            smooth_points(&points, &[level], Smoothing::Smooth, 1.0, 1).unwrap(),
            [(4, Vec3::new(10.0, 10.0, 3.0))]
        );
        // A weight of 0 holds it.
        let held = SmoothLevel {
            moving: &[(4, 0.0)],
            ..level
        };
        assert_eq!(
            smooth_points(&points, &[held], Smoothing::Smooth, 1.0, 1).unwrap(),
            []
        );
    }

    #[test]
    fn every_step_reads_the_positions_of_the_step_before_in_any_order() {
        let (mut points, faces) = grid(4, 3);
        points[5].z = 6.0;
        for moving in [[5, 6], [6, 5]] {
            // 5 goes to the average of 1, 4, 6 and 9; 6 still sees 5 at 6 mm: 6 / 4.
            let once = one(&points, &faces, &[], &moving, Smoothing::Smooth, 1.0, 1);
            close(once[5], [10.0, 10.0, 0.0]);
            close(once[6], [20.0, 10.0, 1.5]);
            // Second step: 5 sees 6 at 1.5 mm, 6 sees 5 at 0.
            let twice = one(&points, &faces, &[], &moving, Smoothing::Smooth, 1.0, 2);
            close(twice[5], [10.0, 10.0, 0.375]);
            close(twice[6], [20.0, 10.0, 0.0]);
        }
    }

    #[test]
    fn a_point_can_rest_in_one_step_and_move_in_the_next() {
        let (mut points, faces) = grid(5, 3);
        points[6].z = 8.0;
        // 8 has no lifted neighbour in the first step; 7 rises to 8 / 4 and lifts it in the second.
        let once = one(&points, &faces, &[], &[6, 7, 8], Smoothing::Smooth, 1.0, 1);
        assert_eq!([once[6].z, once[7].z, once[8].z], [0.0, 2.0, 0.0]);
        let twice = one(&points, &faces, &[], &[6, 7, 8], Smoothing::Smooth, 1.0, 2);
        assert_eq!([twice[6].z, twice[7].z, twice[8].z], [0.5, 0.0, 0.5]);
    }

    #[test]
    fn the_finest_ripple_flips_at_full_strength_and_is_gone_at_half() {
        // A closed cage of 4 by 4 faces that wraps around both ways, every other point 1 mm
        // high and the others 1 mm low: the four neighbours of a point lie on the other side.
        // All points share one place in X and Y, which Smooth does not read.
        let high = |k: usize| if (k / 4 + k % 4) % 2 == 0 { 1.0 } else { -1.0 };
        let points: Vec<_> = (0..16).map(|k| Vec3::new(0.0, 0.0, high(k))).collect();
        let at = |row: usize, column: usize| row % 4 * 4 + column % 4;
        let faces: Vec<_> = (0..16)
            .map(|k| {
                let (row, column) = (k / 4, k % 4);
                vec![
                    at(row, column),
                    at(row + 1, column),
                    at(row + 1, column + 1),
                    at(row, column + 1),
                ]
            })
            .collect();
        let all: Vec<usize> = (0..16).collect();
        let heights = |strength, iterations| {
            let moved = one(
                &points,
                &faces,
                &[],
                &all,
                Smoothing::Smooth,
                strength,
                iterations,
            );
            moved.iter().map(|point| point.z).collect::<Vec<_>>()
        };
        // A full step lands on the average of the neighbours: the ripple flips, and flips back.
        assert_eq!(
            heights(1.0, 1),
            (0..16).map(|k| -high(k)).collect::<Vec<_>>()
        );
        assert_eq!(heights(1.0, 2), (0..16).map(high).collect::<Vec<_>>());
        // Half a step takes it out.
        assert_eq!(heights(0.5, 1), [0.0; 16]);
    }

    #[test]
    fn a_rim_point_off_the_line_slides_on_the_given_rim_and_does_not_rise() {
        // A sheet of 20 by 20 mm. 1 on its rim lies 1 mm from the corner 0 and 0.5 mm off the
        // rim: above the sheet, or outside it in its plane. The rim as given goes √1.25 to 1 and
        // 17 times as far on to the corner 2, so the middle of the corners lies 8 of those 17
        // parts beyond 1, where 9/17 of the 0.5 mm are left.
        let ways = [
            (Vec3::Z * 0.5, Smoothing::Smooth),
            (Vec3::Y * -0.5, Smoothing::EvenOut),
        ];
        for (off, mode) in ways {
            let (mut points, faces) = grid(3, 3);
            points[1] = Vec3::X + off;
            let ends = |strength, iterations, parts: f64| {
                let ended = one(&points, &faces, &[], &[1], mode, strength, iterations)[1];
                let beyond = Vec3::X * (1.0 + 19.0 * parts / 17.0) + off * (1.0 - parts / 17.0);
                close(ended, beyond.to_array());
            };
            // Half strength goes 4 parts, to x = 93/17 and 13/34 mm off the rim, and 2 more on
            // the same edge in a second step.
            ends(0.5, 1, 4.0);
            ends(0.5, 2, 6.0);
            // It ends in the middle, however strong and however often.
            ends(1.0, 1, 8.0);
            ends(1.0, 100, 8.0);
            ends(0.5, 100, 8.0);
        }
    }

    #[test]
    fn two_lifted_rim_points_side_by_side_do_not_rise() {
        // The rim 0..6 along X, 4 at 20 mm and 5 at 30. 2 and 3 stand 0.5 mm high, 1 mm inside
        // 1 and 4.
        let (mut points, faces) = grid(6, 3);
        let lifted = [(11.0, 0.5), (19.0, 0.5), (20.0, 0.0), (30.0, 0.0)];
        for (point, (x, z)) in points[2..6].iter_mut().zip(lifted) {
            *point = Vec3::new(x, 0.0, z);
        }
        let run = |mode, by, times| one(&points, &faces, &[], &[1, 2, 3, 4], mode, by, times);
        // Along the given rim, 1 to 4 lie at 10, 10 + w, 18 + w and 18 + 2w, with w = √1.25
        // for a flank, between 0 and 28 + 2w. Half a step toward the middle of its neighbours
        // takes 1 back by (10 - w) / 4 and 2 on by 2 - w / 4 along the top; 3 and 4 mirror them.
        let w = 1.25_f64.sqrt() / 4.0;
        let once = run(Smoothing::Smooth, 0.5, 1);
        let ended = [7.5 + w, 13.0 - w, 17.0 + w, 22.5 - w];
        for ((point, x), z) in once[1..].iter().zip(ended).zip([0.0, 0.5, 0.5, 0.0]) {
            close(*point, [x, 0.0, z]);
        }
        // No point ends above the given rim, however strong and however often.
        for (strength, iterations) in [(0.5, 100), (1.0, 1), (1.0, 100)] {
            let ended = run(Smoothing::EvenOut, strength, iterations);
            assert!(ended.iter().all(|point| point.z <= 0.5), "{ended:?}");
        }
    }

    #[test]
    fn a_straight_rim_stays_straight_and_its_points_keep_their_order() {
        // Two rims of six points along X; the inner points of the lower one bunch up at its ends.
        let (mut points, faces) = grid(6, 2);
        for (id, x) in [(1, 2.0), (2, 3.0), (3, 31.0), (4, 49.0)] {
            points[id].x = x;
        }
        let run = |moving: &[(usize, f64)], strength, iterations| {
            let level = SmoothLevel {
                faces: &faces,
                creased_edges: &[],
                moving,
            };
            let mode = Smoothing::Smooth;
            let moved = smooth_points(&points, &[level], mode, strength, iterations);
            after(&points, &moved.unwrap())
        };
        let lower = |ended: &[Vec3], xs: [f64; 6]| {
            for (point, x) in ended.iter().zip(xs) {
                close(*point, [x, 0.0, 0.0]);
            }
        };
        let all: Vec<_> = (0..12).map(|id| (id, 1.0)).collect();
        // Every point steps to the middle of its neighbours of the step before.
        let once = run(&all, 1.0, 1);
        lower(&once, [0.0, 1.5, 16.5, 26.0, 40.5, 50.0]);
        assert_eq!(once[6..], points[6..]);
        for iterations in [2, 3, 50] {
            let later = run(&all, 1.0, iterations);
            assert!(later[..6].windows(2).all(|pair| pair[0].x < pair[1].x));
            assert!(later[..6]
                .iter()
                .all(|point| point.y == 0.0 && point.z == 0.0));
        }
        // Half steps settle on the even spacing.
        for (id, point) in run(&all, 0.5, 100)[..6].iter().enumerate() {
            assert!((point.x - 10.0 * id as f64).abs() < 0.01, "{point:?}");
        }
        // A run ends at a point that is not moving. With 1 and 2 only, 3 holds at 31: they
        // step to (0 + 3) / 2 and (2 + 31) / 2, then to (0 + 16.5) / 2 and (1.5 + 31) / 2.
        let twice = run(&[(1, 1.0), (2, 1.0)], 1.0, 2);
        lower(&twice, [0.0, 8.25, 16.25, 31.0, 49.0, 50.0]);
        // A weight scales the steps of its point. 2 at half weight goes half the way to 16.5,
        // then half the way from there to 16.25; 1 follows to 9.75 / 2.
        let weighted = run(&[(1, 1.0), (2, 0.5)], 1.0, 2);
        lower(&weighted, [0.0, 4.875, 13.0, 31.0, 49.0, 50.0]);
        // A corner of the sheet has rim edges only and stays, wherever it is.
        points[0] = Vec3::new(3.0, 2.0, 1.0);
        let moving = [0];
        assert_eq!(
            one(&points, &faces, &[], &moving, Smoothing::Smooth, 1.0, 3),
            points
        );
    }

    #[test]
    fn a_closed_rim_slides_on_its_given_edges_and_around_its_first_point() {
        let (mut points, faces) = tube(8);
        let all: Vec<_> = (0..16).collect();
        let mode = Smoothing::Smooth;
        let run = |points: &[Vec3], by, times| {
            one(points, &faces, &[], &all, mode, by, times)[8..].to_vec()
        };
        // An even ring is at rest.
        assert_eq!(run(&points, 1.0, 5), points[8..]);
        // 8, the first point of the upper rim, slid a fifth of a step toward 9: its edge from 15
        // spans 54 degrees and is 40 sin 27° long, its edge to 9 40 sin 18°. It steps half the
        // difference back along the edge from 15, across where the rim begins.
        points[8] = on_ring(0.2 / 8.0, 5.0);
        let back = 40.0 * det::sin(27.0_f64.to_radians());
        let ahead = 40.0 * det::sin(18.0_f64.to_radians());
        let stepped = points[8] + (points[15] - points[8]) * ((back - ahead) / 2.0 / back);
        close(run(&points, 1.0, 1)[0], stepped.to_array());
        // Every point of the upper rim slid by up to 0.175 of a step, on the flat ring and on
        // one that rises and falls by 3 mm twice around. Neither turns by more than 58 degrees.
        for saddle in [0.0, 3.0] {
            for k in 0..8 {
                let turns = (k as f64 + 0.35 * ((k * 7 + 3) % 5) as f64 / 4.0 - 0.175) / 8.0;
                let rise = saddle * det::cos(2.0 * std::f64::consts::TAU * turns);
                points[8 + k] = on_ring(turns, 5.0 + rise);
            }
            let rim = &points[8..];
            let length: f64 = (0..8).map(|k| (rim[(k + 1) % 8] - rim[k]).length()).sum();
            for (strength, iterations) in [(0.5, 1), (0.3, 7), (1.0, 100), (0.5, 100)] {
                // Each point ends on an edge of the given rim, and they keep their order around
                // it: where they lie falls back once, at the start of the rim.
                let ended = run(&points, strength, iterations);
                let ended: Vec<_> = ended.iter().map(|&point| on_line(rim, point)).collect();
                assert!(ended.iter().all(|&(off, _)| off < 1e-9), "{ended:?}");
                let gap = |k: usize| ended[(k + 1) % 8].1 - ended[k].1;
                assert_eq!((0..8).filter(|&k| gap(k) < 0.0).count(), 1, "{ended:?}");
                // Half steps settle on an even spacing along the given rim.
                let even = |k| (gap(k).rem_euclid(length) - length / 8.0).abs() < 1e-5;
                assert!((strength, iterations) != (0.5, 100) || (0..8).all(even));
            }
            // The strength can be dragged: a step is at most half the rim long, under 75 mm, so
            // five steps at strengths 1e-6 apart end at most 5 * 75e-6 mm apart.
            for strength in (1..50).map(|k| f64::from(k) / 50.0) {
                let (here, there) = (run(&points, strength, 5), run(&points, strength + 1e-6, 5));
                assert!((0..8).all(|k| (here[k] - there[k]).length() < 3.75e-4));
            }
        }
    }

    #[test]
    fn a_point_where_the_rim_turns_by_more_than_75_degrees_is_a_corner_and_stays() {
        // 1 at 10 mm on the rim from 0; 2 lies 5 mm from it where the rim has turned upward.
        let (mut points, faces) = grid(3, 3);
        let turned = |degrees: f64| {
            let angle = degrees.to_radians();
            Vec3::new(10.0 + 5.0 * det::cos(angle), 0.0, 5.0 * det::sin(angle))
        };
        for mode in [Smoothing::Smooth, Smoothing::EvenOut] {
            points[2] = turned(74.9);
            // 0 is 10 mm away and 2 is 5: half the difference toward 0.
            close(
                one(&points, &faces, &[], &[1], mode, 1.0, 1)[1],
                [7.5, 0.0, 0.0],
            );
            for degrees in [75.1, 90.0, 180.0] {
                points[2] = turned(degrees);
                assert_eq!(one(&points, &faces, &[], &[1], mode, 1.0, 3), points);
            }
        }
        // A hole of two faces in a sheet of 4 by 3. Its rim 6, 7, 8, 13, 12, 11 turns by 90
        // degrees at 6, 8, 13 and 11. 7 on its long side, 13 mm from 6 and 7 from 8, steps to the
        // middle. The corners stay, though 6 and 8 have a nearer and a farther neighbour.
        let (mut points, mut faces) = grid(5, 4);
        faces.retain(|face| !face.contains(&7) || !face.contains(&12));
        assert_eq!(faces.len(), 10);
        points[7].x = 23.0;
        let level = SmoothLevel {
            faces: &faces,
            creased_edges: &[],
            moving: &[6, 7, 8, 13, 12, 11].map(|id| (id, 1.0)),
        };
        assert_eq!(
            smooth_points(&points, &[level], Smoothing::Smooth, 1.0, 1).unwrap(),
            [(7, Vec3::new(20.0, 10.0, 0.0))]
        );
    }

    #[test]
    fn crease_points_step_only_along_the_crease_and_its_ends_stay() {
        let (mut points, faces) = grid(3, 3);
        // A crease through 3, 4 and 5. 4 lies 18.5 from 3 and 10 from 5 (17.5 and 8 along, 6 up).
        // 3 and 5 are on the rim and stay: 4 steps toward 3 by half the difference, 4.25, which
        // leaves it 14.25 of 18.5 away.
        points[4] = Vec3::new(17.5, 10.0, 6.0);
        points[5].x = 25.5;
        for mode in [Smoothing::Smooth, Smoothing::EvenOut] {
            close(
                one(&points, &faces, &[[3, 4], [5, 4]], &[4], mode, 1.0, 1)[4],
                [17.5 * 14.25 / 18.5, 10.0, 6.0 * 14.25 / 18.5],
            );
            // A crease that ends at 4, three creases that meet there, and a crease that ends on the rim at 1.
            for creased in [vec![[3, 4]], vec![[3, 4], [4, 5], [1, 4]]] {
                assert_eq!(
                    one(&points, &faces, &creased, &[4, 1], mode, 1.0, 2),
                    points
                );
            }
        }
        // Without a crease it is an interior point: 1 and 7 at x = 10, 3 at 0 and 5 at 25.5.
        close(
            one(&points, &faces, &[], &[4], Smoothing::Smooth, 1.0, 1)[4],
            [11.375, 10.0, 0.0],
        );
        // A crease 4, 5, 6, 7 that goes 10 mm along, 5 mm up a slope and 16 mm along. In a
        // full step 5 comes back to 15 / 2 and 6 goes on to (10 + 31) / 2 of the 31 mm; in the
        // next 5 goes to 20.5 / 2, a quarter of a millimetre up the slope where it is given,
        // and 6 comes back to (7.5 + 31) / 2.
        let (mut points, faces) = grid(4, 3);
        points[6] = Vec3::new(14.0, 10.0, 3.0);
        points[7] = Vec3::new(30.0, 10.0, 3.0);
        let creased = [[4, 5], [5, 6], [6, 7]];
        for mode in [Smoothing::Smooth, Smoothing::EvenOut] {
            let once = one(&points, &faces, &creased, &[5, 6], mode, 1.0, 1);
            close(once[5], [7.5, 10.0, 0.0]);
            close(once[6], [19.5, 10.0, 3.0]);
            let twice = one(&points, &faces, &creased, &[5, 6], mode, 1.0, 2);
            close(twice[5], [10.2, 10.0, 0.15]);
            close(twice[6], [18.25, 10.0, 3.0]);
        }
    }

    #[test]
    fn even_out_takes_only_the_part_of_the_step_along_the_cage() {
        let (mut points, faces) = grid(3, 3);
        // The ring around 4 lies in z = 0, so the cage normal at 4 is Z wherever 4 is.
        points[4].z = 6.0;
        assert_eq!(
            one(&points, &faces, &[], &[4], Smoothing::EvenOut, 1.0, 1),
            points
        );
        points[4] = Vec3::new(13.0, 10.0, 6.0);
        close(
            one(&points, &faces, &[], &[4], Smoothing::EvenOut, 1.0, 1)[4],
            [10.0, 10.0, 6.0],
        );
        close(
            one(&points, &faces, &[], &[4], Smoothing::EvenOut, 0.5, 1)[4],
            [11.5, 10.0, 6.0],
        );
    }

    #[test]
    fn a_star_point_with_three_edges_steps_like_any_interior_point() {
        // A cube of side 2 about the origin; 0 is the corner (1, 1, 1), pulled out to (2, 1, 1).
        let corners = [
            [1, 1, 1],
            [-1, 1, 1],
            [-1, -1, 1],
            [1, -1, 1],
            [1, 1, -1],
            [-1, 1, -1],
            [-1, -1, -1],
            [1, -1, -1],
        ];
        let mut points: Vec<_> = corners
            .iter()
            .map(|&[x, y, z]| Vec3::new(f64::from(x), f64::from(y), f64::from(z)))
            .collect();
        let faces = [
            [0, 1, 2, 3],
            [7, 6, 5, 4],
            [0, 3, 7, 4],
            [1, 5, 6, 2],
            [0, 4, 5, 1],
            [3, 2, 6, 7],
        ]
        .map(Vec::from);
        points[0].x = 2.0;
        // Its neighbours 1, 3 and 4 average to (1/3, 1/3, 1/3).
        let third = 1.0 / 3.0;
        close(
            one(&points, &faces, &[], &[0], Smoothing::Smooth, 1.0, 1)[0],
            [third; 3],
        );
        // The six points around it are the same after a turn about (1, 1, 1), so that is the cage
        // normal. The step (-5/3, -2/3, -2/3) has -√3 of it: what is left is (-2/3, 1/3, 1/3).
        close(
            one(&points, &faces, &[], &[0], Smoothing::EvenOut, 1.0, 1)[0],
            [4.0 * third; 3],
        );
    }

    #[test]
    fn a_point_with_no_cage_normal_stays_and_rim_points_in_one_place_slide_apart() {
        let (mut points, faces) = grid(3, 3);
        // Every point but 4 on the X axis: the faces around 4 have no area.
        for (id, point) in points.iter_mut().enumerate() {
            point.y = if id == 4 { 5.0 } else { 0.0 };
        }
        assert_eq!(
            one(&points, &faces, &[], &[4], Smoothing::EvenOut, 1.0, 4),
            points
        );
        // Smooth needs no normal: 1 at (10, 0), 3 at (0, 0), 5 at (20, 0) and 7 at (10, 0).
        close(
            one(&points, &faces, &[], &[4], Smoothing::Smooth, 1.0, 1)[4],
            [10.0, 0.0, 0.0],
        );
        // A rim point in one place with a neighbour slides away from it: 1 on 0, and 2 at 20 mm.
        points[1] = points[0];
        close(
            one(&points, &faces, &[], &[1], Smoothing::Smooth, 1.0, 1)[1],
            [10.0, 0.0, 0.0],
        );
        // 2 and 3 in one place with 4, the end of their rim of 40 mm, and 1 at 10 mm: 1 slides
        // to (0 + 40) / 2 and 2 to (10 + 40) / 2. 3 has no way to go.
        let (mut ends, wide) = grid(5, 3);
        (ends[2], ends[3]) = (ends[4], ends[4]);
        let ended = one(&ends, &wide, &[], &[1, 2, 3], Smoothing::Smooth, 1.0, 1);
        for (point, x) in ended.iter().zip([0.0, 20.0, 25.0, 40.0, 40.0]) {
            close(*point, [x, 0.0, 0.0]);
        }
        // Neither has a point with both neighbours in its place, nor a closed rim in one place.
        points[2] = points[0];
        assert_eq!(
            one(&points, &faces, &[], &[1], Smoothing::Smooth, 1.0, 1),
            points
        );
        let (mut points, faces) = tube(8);
        points[8..].fill(Vec3::Z * 5.0);
        let all: Vec<_> = (0..16).collect();
        assert_eq!(
            one(&points, &faces, &[], &all, Smoothing::Smooth, 1.0, 3),
            points
        );
    }

    /// Two faces side by side, the right one refined once. Level 0 is the six points 0..6 of
    /// `grid(3, 2)`; level 1 is the grid of half the spacing, with the points 6..15 added.
    fn refined() -> (Vec<Vec3>, Vec<Vec<usize>>, Vec<Vec<usize>>) {
        let (mut points, coarse) = grid(3, 2);
        let added = [
            [5, 0],
            [15, 0],
            [0, 5],
            [5, 5],
            [10, 5],
            [15, 5],
            [20, 5],
            [5, 10],
            [15, 10],
        ];
        points.extend(added.map(|[x, y]| Vec3::new(f64::from(x), f64::from(y), 0.0)));
        let fine = [
            [0, 6, 9, 8],
            [6, 1, 10, 9],
            [1, 7, 11, 10],
            [7, 2, 12, 11],
            [8, 9, 13, 3],
            [9, 10, 4, 13],
            [10, 11, 14, 4],
            [11, 12, 5, 14],
        ];
        (points, coarse, fine.map(Vec::from).to_vec())
    }

    #[test]
    fn a_point_of_a_refined_cage_finds_its_neighbours_in_its_own_level() {
        let (mut points, coarse, fine) = refined();
        let levels = |low: &'static [(usize, f64)], high: &'static [(usize, f64)]| {
            [
                SmoothLevel {
                    faces: &coarse,
                    creased_edges: &[],
                    moving: low,
                },
                SmoothLevel {
                    faces: &fine,
                    creased_edges: &[],
                    moving: high,
                },
            ]
        };
        // 10 lies on the side of the unrefined face. Its level has four neighbours, 9 inside
        // that face among them, and they average to where it is. So do 0 and 2 for the rim
        // point 1, though 7 on the refined side is nearer than 0.
        for mode in [Smoothing::Smooth, Smoothing::EvenOut] {
            let flat = smooth_points(
                &points,
                &levels(&[(1, 1.0), (4, 1.0)], &[(10, 1.0), (11, 1.0), (7, 1.0)]),
                mode,
                1.0,
                3,
            );
            assert_eq!(flat.unwrap(), []);
        }
        // 7 slid toward 1 on the refined side: 1 still rests in the middle of 0 and 2, the rim
        // neighbours of its level. Between 6 and 7 it would step to x = 10.5.
        points[7].x = 16.0;
        let rested = smooth_points(
            &points,
            &levels(&[(1, 1.0)], &[]),
            Smoothing::Smooth,
            1.0,
            1,
        );
        assert_eq!(rested.unwrap(), []);
        points[7].x = 15.0;
        // Lifted, 10 comes down to the average of 1, 4, 9 and 11. 4 lies on the rim of level 0
        // in the middle of 3 and 5, and stays.
        points[10].z = 3.0;
        let lowered = smooth_points(
            &points,
            &levels(&[(4, 1.0)], &[(10, 1.0)]),
            Smoothing::Smooth,
            1.0,
            1,
        );
        assert_eq!(lowered.unwrap(), [(10, Vec3::new(10.0, 5.0, 0.0))]);
        // 1 slid along the rim comes back to the middle of 0 and 2, and 10 sees it 2 mm aside.
        points[1].x = 12.0;
        let both = smooth_points(
            &points,
            &levels(&[(1, 1.0)], &[(10, 1.0)]),
            Smoothing::Smooth,
            1.0,
            1,
        );
        assert_eq!(
            both.unwrap(),
            [
                (1, Vec3::new(10.0, 0.0, 0.0)),
                (10, Vec3::new(10.5, 5.0, 0.0))
            ]
        );
        // 7 slid too: it steps to the middle of 1, as given, and 2, and 1 still moves in its
        // own level.
        points[7].x = 17.0;
        let rim = smooth_points(
            &points,
            &levels(&[(1, 1.0)], &[(7, 1.0)]),
            Smoothing::Smooth,
            1.0,
            1,
        );
        assert_eq!(
            rim.unwrap(),
            [
                (1, Vec3::new(10.0, 0.0, 0.0)),
                (7, Vec3::new(16.0, 0.0, 0.0))
            ]
        );
        // A point moves in one level only.
        assert!(smooth_points(
            &points,
            &levels(&[(1, 1.0)], &[(1, 1.0)]),
            Smoothing::Smooth,
            1.0,
            1
        )
        .is_err());
    }

    #[test]
    fn hostile_input_is_refused() {
        let (points, faces) = grid(3, 3);
        let run = |points: &[Vec3],
                   faces: &[Vec<usize>],
                   moving: &[(usize, f64)],
                   strength: f64,
                   iterations: usize| {
            smooth_points(
                points,
                &[SmoothLevel {
                    faces,
                    creased_edges: &[],
                    moving,
                }],
                Smoothing::EvenOut,
                strength,
                iterations,
            )
            .map_err(|error| error.to_string())
        };
        let refused = |reason: &str| Err(format!("form cage: invalid input: {reason}"));
        assert!(run(&points, &faces, &[(4, 1.0)], 1.0, 100).is_ok());
        for iterations in [0, 101, usize::MAX] {
            assert_eq!(
                run(&points, &faces, &[(4, 1.0)], 1.0, iterations),
                refused("iterations must be 1 to 100")
            );
        }
        for strength in [0.0, -0.5, 1.5, f64::NAN, f64::INFINITY] {
            assert_eq!(
                run(&points, &faces, &[(4, 1.0)], strength, 1),
                refused("strength must be above 0 and at most 1")
            );
        }
        for weight in [-0.1, 2.0, f64::NAN] {
            assert_eq!(
                run(&points, &faces, &[(4, weight)], 1.0, 1),
                refused("give each point a weight from 0 to 1")
            );
        }
        for moving in [[(9, 1.0), (4, 1.0)], [(4, 1.0), (4, 1.0)]] {
            assert_eq!(
                run(&points, &faces, &moving, 1.0, 1),
                refused("a point to smooth is not in the cage or is listed twice")
            );
        }
        for face in [vec![], vec![0, 1], vec![0, 1, 1, 3], vec![0, 1, 9]] {
            assert!(run(&points, &[face], &[(1, 1.0)], 1.0, 1).is_err());
        }
        // The most faces, and one more.
        let mut many = vec![vec![0, 1, 4]; MAX_FACES];
        assert!(run(&points, &many, &[(4, 1.0)], 1.0, 1).is_ok());
        many.push(vec![0, 1, 4]);
        assert_eq!(
            run(&points, &many, &[(4, 1.0)], 1.0, 1),
            refused("smoothing cage budget exceeded")
        );
        // As many creases as a level may have face corners, and one more, which is refused
        // whatever its edges are: here they are no edges of the cage.
        let creased = |creases: usize| {
            let level = SmoothLevel {
                faces: &faces,
                creased_edges: &vec![[0, 8]; creases],
                moving: &[(4, 1.0)],
            };
            smooth_points(&points, &[level], Smoothing::EvenOut, 1.0, 1)
                .map_err(|error| error.to_string())
        };
        assert!(creased(MAX_CORNERS).is_ok());
        assert_eq!(
            creased(MAX_CORNERS + 1),
            refused("smoothing cage budget exceeded")
        );
        // 24 faces that go 3 334 times around three points have 240 048 corners, 48 too many.
        let wound: Vec<usize> = [0, 1, 4].into_iter().cycle().take(10_002).collect();
        assert!(run(&points, &vec![wound.clone(); 23], &[(4, 1.0)], 1.0, 1).is_ok());
        assert_eq!(
            run(&points, &vec![wound; 24], &[(4, 1.0)], 1.0, 1),
            refused("smoothing needs faces of three or more points within the cage budget")
        );
        let mut far = points.clone();
        far[8].x = f64::INFINITY;
        assert!(run(&far, &faces, &[(4, 1.0)], 1.0, 1).is_err());
        assert!(run(&[], &[], &[], 1.0, 1).is_err());
        assert!(run(
            &vec![Vec3::ZERO; MAX_POINTS + 1],
            &faces,
            &[(4, 1.0)],
            1.0,
            1
        )
        .is_err());
        // A sheet 0.2 mm wide that ends 0.1 mm inside the coordinate budget and falls by its
        // width toward it. Its middle point, lifted 1 mm, has the normal of the sheet: half of
        // its step straight down is along the sheet, 0.5 mm outward.
        let mut sheet = points.clone();
        for (id, point) in sheet.iter_mut().enumerate() {
            let across = 0.1 * (id % 3) as f64;
            *point = Vec3::new(99_999.7 + across, point.y, 0.1 - across);
        }
        sheet[4].z = 1.0;
        assert!(run(&sheet, &faces, &[(4, 0.2)], 1.0, 1).is_ok());
        assert_eq!(
            run(&sheet, &faces, &[(4, 1.0)], 1.0, 1),
            refused("smoothed points exceed the Form coordinate budget")
        );
        // A Form has five levels at most.
        let level = SmoothLevel {
            faces: &faces,
            creased_edges: &[],
            moving: &[],
        };
        assert!(smooth_points(&points, &[level; 5], Smoothing::Smooth, 1.0, 1).is_ok());
        assert!(smooth_points(&points, &[level; 6], Smoothing::Smooth, 1.0, 1).is_err());
    }

    #[test]
    fn the_largest_cage_runs_and_larger_work_is_refused() {
        // 173 by 173 quads are 29 929 faces, the most a cage may have, on 30 276 points. An
        // interior point counts 4 neighbours and 4 faces of 4 corners: 59 168 000 in all.
        let (points, faces) = grid(174, 174);
        assert!(faces.len() <= MAX_FACES && faces.len() + 174 > MAX_FACES);
        let moving: Vec<_> = (0..points.len()).map(|id| (id, 1.0)).collect();
        let level = [SmoothLevel {
            faces: &faces,
            creased_edges: &[],
            moving: &moving,
        }];
        // Nothing moves in a flat, even cage.
        assert_eq!(
            smooth_points(&points, &level, Smoothing::EvenOut, 1.0, 100).unwrap(),
            []
        );
        // Faces of 32 points: 1 099 strips between 1 100 columns of 16 points. A point off the
        // rim counts 2 neighbours and 2 faces of 32 corners, one on the rim nothing:
        // 1 098 * 14 * 66 = 1 014 552 in each iteration.
        let (points, _) = grid(1100, 16);
        let strips: Vec<Vec<usize>> = (0..1099)
            .map(|strip| {
                (0..16)
                    .map(|row| row * 1100 + strip)
                    .chain((0..16).rev().map(|row| row * 1100 + strip + 1))
                    .collect()
            })
            .collect();
        let moving: Vec<_> = (0..points.len()).map(|id| (id, 1.0)).collect();
        let level = [SmoothLevel {
            faces: &strips,
            creased_edges: &[],
            moving: &moving,
        }];
        assert!(smooth_points(&points, &level, Smoothing::EvenOut, 1.0, 98).is_ok());
        assert_eq!(
            smooth_points(&points, &level, Smoothing::EvenOut, 1.0, 99).unwrap_err().to_string(),
            "form cage: invalid input: smoothing work budget exceeded; select fewer points or iterations"
        );
        // Smooth reads no faces.
        assert!(smooth_points(&points, &level, Smoothing::Smooth, 1.0, 100).is_ok());
    }
}
