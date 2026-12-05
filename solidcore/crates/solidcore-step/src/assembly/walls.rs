//! Walls a writer left out of a shallow step, built again. Some writers leave out the side walls
//! of a step they find too shallow to matter (a pocket, a boss or a flat a fraction of a mm
//! deep): the step's floor is then bounded directly by the edges of the face above it, so each
//! of those edges lies on the face above and the depth of the step off the floor. The shell is
//! still closed (each edge is used once by each face), but the floor's edges lie too far off its
//! surface for any tolerance to cover ([`MAX_TOLERANCE`] over [`pcurve::SURFACE_GAP_MARGIN`]),
//! so the floor was left out and the solid came in open.
//!
//! Where the floor is a plane and each such edge is a line or a circular arc that the floor's
//! normal moves onto the floor's plane as a curve of the same kind, the wall is the surface that
//! move sweeps: a plane through a line, or through an arc whose plane holds the normal (a flat cut
//! on a cylinder, bounded by the cylinder's arcs), and a cylinder about the normal through an arc
//! about it (a pocket's round corner). The floor takes the moved edge, the wall takes the edge and
//! the moved edge with a straight edge along the normal at each end that moved, and the solid is
//! closed with exact geometry: every edge lies on both its faces. The material the writer meant
//! is unchanged, for a wall along the normal (the step's own) adds nothing to it.
//!
//! Only a floor that would otherwise be left out is touched, and only where each of its edges
//! that lies too far off is one such edge, used by one other face, lying at most
//! [`MAX_WALL_HEIGHT`] off, and the wall it would get stands across that other face at a crease
//! (as a step's wall meets the face above it). A face whose surface only lies off its edges, as a
//! lid written off the rim of its can, would get a wall that carries the can's own wall on past
//! the rim: that is no step, and like any other floor it keeps the refusal.

use std::collections::HashMap;

use solidcore::eval::projected_wall::{self, ProjectedWall};
use solidcore_convert as c;
use solidcore_ops::pcurve;
use solidcore_record::Vec3;
use solidcore_record::brep::Curve as BCurve;

use super::{Assembly, Bound, EdgeB, MAX_TOLERANCE, R, index, plane_frame, reverse};

/// The highest wall (mm) rebuilt between a floor and the edges it was given: a step a few mm
/// deep at most. An edge further off its face is no missing wall, and the face keeps its refusal.
pub(crate) const MAX_WALL_HEIGHT: f64 = 5.0;
/// The cosine of the least angle (45°) a rebuilt wall makes with the face whose edge it starts
/// from: a step's wall meets the face above it at a crease, never carrying on its surface.
const MIN_WALL_ANGLE_COS: f64 = std::f64::consts::FRAC_1_SQRT_2;
/// One edge of the floor to be given a wall.
struct Planned {
    bound: usize,
    place: usize,
    edge: u32,
    along: bool,
    geometry: ProjectedWall,
    height: f64,
}

impl Assembly<'_> {
    /// Each planar face whose edges lie further off it than any tolerance covers, where every such
    /// edge is a step's edge with its wall left out (see the module's notes), given those walls:
    /// how many walls were built and the highest.
    pub(super) fn rebuild_missing_walls(&mut self, shells: &mut [Vec<(u32, bool)>]) -> R<(usize, f64)> {
        let mut uses: HashMap<u32, Vec<usize>> = HashMap::new();
        for (fi, face) in self.faces.iter().enumerate() {
            for l in &face.loops {
                if let Bound::Edges(es) = l {
                    for (e, _) in es {
                        uses.entry(*e).or_default().push(fi);
                    }
                }
            }
        }
        // Choose all repairs against the original topology. Competing floors that need
        // walls from the same edge have no unambiguous repair, in either face order.
        let mut plans = Vec::new();
        let mut claims = HashMap::<u32, usize>::new();
        for fi in 0..self.faces.len() {
            let Some((si, side)) =
                shells.iter().enumerate().find_map(|(si, s)| s.iter().find(|(f, _)| *f as usize == fi).map(|&(_, side)| (si, side)))
            else {
                continue;
            };
            let Some(plan) = self.plan_walls(fi, &uses)? else { continue };
            for p in &plan {
                *claims.entry(p.edge).or_default() += 1;
            }
            plans.push((fi, si, side, plan));
        }
        let (mut built, mut highest) = (0usize, 0.0f64);
        for (fi, si, side, plan) in plans {
            if plan.iter().any(|p| claims.get(&p.edge) != Some(&1)) {
                continue;
            }
            let (walls, high) = self.build_walls(fi, side, &plan)?;
            let shell = shells.get_mut(si).ok_or("shell reference")?;
            shell.extend(walls);
            built += plan.len();
            highest = highest.max(high);
        }
        Ok((built, highest))
    }

    /// The edges of face `fi` that lie off it as a step's edges whose walls were left out, when
    /// every edge too far off it is one, the face is a plane, and each vertex those edges move
    /// is moved with all its edges in the face; else `None`.
    fn plan_walls(&self, fi: usize, uses: &HashMap<u32, Vec<usize>>) -> R<Option<Vec<Planned>>> {
        let Some(face) = self.faces.get(fi) else { return Ok(None) };
        let Some((o, n)) = plane_frame(&face.surface) else { return Ok(None) };
        let mut plan = Vec::new();
        for (bi, bound) in face.loops.iter().enumerate() {
            let Bound::Edges(es) = bound else { continue };
            for (place, &(e, along)) in es.iter().enumerate() {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let Ok(curve) = c::curve(&edge.curve) else { return Ok(None) };
                let Some(heights @ [[_, lo], [_, hi]]) = projected_wall::height_extrema(&curve, edge.interval, c::vec3(o), c::vec3(n)) else {
                    let limit = MAX_TOLERANCE / pcurve::SURFACE_GAP_MARGIN;
                    if crate::kernel::curve_axis_range(&edge.curve, edge.interval, o, n).is_some_and(|range| range.lo >= -limit && range.hi <= limit)
                    {
                        continue;
                    }
                    return Ok(None);
                };
                let gap = lo.abs().max(hi.abs());
                if !(pcurve::SURFACE_GAP_MARGIN * gap > MAX_TOLERANCE) {
                    continue;
                }
                let Some(faces) = uses.get(&e) else { return Ok(None) };
                let [a, b] = faces.as_slice() else { return Ok(None) };
                let other = match (fi == *a, fi == *b) {
                    (true, false) => *b,
                    (false, true) => *a,
                    _ => return Ok(None),
                };
                if gap > MAX_WALL_HEIGHT || gap <= 100.0 * self.tol {
                    return Ok(None);
                }
                let Some(geometry) = projected_wall::wall(&curve, edge.interval, c::vec3(o), c::vec3(n), heights, self.tol) else {
                    return Ok(None);
                };
                let support = &self.faces.get(other).ok_or("face reference")?.surface;
                let Ok(support) = c::surface(support) else { return Ok(None) };
                if geometry.stands_across(&support, MAX_TOLERANCE, MIN_WALL_ANGLE_COS) != Some(true) {
                    return Ok(None);
                }
                plan.push(Planned { bound: bi, place, edge: e, along, geometry, height: gap });
            }
        }
        if plan.is_empty() {
            return Ok(None);
        }
        // A vertex that moves moves for every edge of the face at it: else the face's loop parts.
        for bound in &face.loops {
            let Bound::Edges(es) = bound else { continue };
            for &(e, _) in es {
                if plan.iter().any(|p| p.edge == e) {
                    continue;
                }
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                for v in edge.vertices {
                    if self.moves(v, o, n)?.is_some() && plan.iter().any(|p| self.edges.get(p.edge as usize).is_some_and(|x| x.vertices.contains(&v)))
                    {
                        return Ok(None);
                    }
                }
            }
        }
        Ok(Some(plan))
    }

    /// Where vertex `v` moves normally onto the floor, when it lies off by more than its tolerance.
    fn moves(&self, v: u32, o: Vec3, n: Vec3) -> R<Option<Vec3>> {
        let x = self.vertices.get(v as usize).ok_or("vertex reference")?;
        let (q, h) = projected_wall::project(c::vec3(x.point.into()), c::vec3(o), c::vec3(n));
        Ok((h.abs() > x.tolerance.max(self.tol)).then(|| c::record_vec3(q)))
    }

    /// The walls of face `fi` (the side `side` in its shell) for its planned edges: each edge's
    /// moved copy put in the face in its place, the edge and its copy joined by a wall with a
    /// straight edge at each end that moved. Each wall as its shell lists it, and the highest.
    fn build_walls(&mut self, fi: usize, side: bool, plan: &[Planned]) -> R<(Vec<(u32, bool)>, f64)> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        let origin = face.origin;
        let (o, n) = plane_frame(&face.surface).ok_or("a wall's floor is no plane")?;
        // Each vertex that moves: its copy on the plane, and the straight edge from it to that
        // where an open edge ends at it (a closed edge's wall is a band, with no edge across).
        let mut copies: HashMap<u32, u32> = HashMap::new();
        let mut rises: HashMap<u32, u32> = HashMap::new();
        let mut walls = Vec::new();
        let mut highest = 0.0f64;
        for p in plan {
            let edge = self.edges.get(p.edge as usize).ok_or("edge reference")?.clone();
            let [v0, v1] = edge.vertices;
            let closed = v0 == v1;
            let mut ends = edge.vertices;
            for end in &mut ends {
                let v = *end;
                let at = self.vertices.get(v as usize).ok_or("vertex reference")?.point;
                let copy = match copies.get(&v) {
                    Some(&copy) => copy,
                    None => {
                        let Some(q) = self.moves(v, o, n)? else { continue };
                        let copy = self.add_vertex(q.into())?;
                        copies.insert(v, copy);
                        copy
                    }
                };
                if !closed && !rises.contains_key(&v) {
                    let rise = index(self.edges.len())?;
                    let end_at = self.point(copy)?;
                    self.edges.push(EdgeB {
                        curve: BCurve::Line { start: at, end: end_at },
                        interval: [0.0, 1.0],
                        vertices: [v, copy],
                        tolerance: self.tol,
                        pcurve_tolerance: self.pcurve_tolerance(),
                        form: None,
                        origin: None,
                    });
                    rises.insert(v, rise);
                }
                *end = copy;
            }
            let [e0, e1] = ends;
            let [a, b] = [self.point(e0)?, self.point(e1)?];
            let (curve, interval) = match &p.geometry.projected {
                Some(curve) => (c::record_curve(curve.clone()).map_err(|e| e.to_string())?, edge.interval),
                None => (BCurve::Line { start: a, end: b }, [0.0, 1.0]),
            };
            let surface = c::record_surface(p.geometry.surface.clone()).map_err(|e| e.to_string())?;
            highest = highest.max(p.height);
            let copy = index(self.edges.len())?;
            self.edges.push(EdgeB {
                curve,
                interval,
                vertices: ends,
                tolerance: self.tol,
                pcurve_tolerance: self.pcurve_tolerance(),
                form: None,
                origin: None,
            });
            // The face takes the copy in the edge's place, the same way along.
            if let Some(Bound::Edges(es)) = self.faces.get_mut(fi).and_then(|f| f.loops.get_mut(p.bound))
                && let Some(u) = es.get_mut(p.place)
            {
                *u = (copy, p.along);
            }
            // The wall runs along the edge as the face did (each edge's two faces run along it
            // opposite ways, seen from outside), round by the rise at its end, back along the
            // copy and up the rise at its start.
            let forward = p.along == side;
            let [start, end] = if forward { [v0, v1] } else { [v1, v0] };
            let rise_at = |v: u32| rises.get(&v).copied();
            let mut bounds = Vec::new();
            if closed {
                // A closed edge: the wall is a band between it and its copy, two loops.
                bounds.push(Bound::Edges(vec![(p.edge, forward)]));
                bounds.push(Bound::Edges(vec![(copy, !forward)]));
            } else {
                let mut walk = vec![(p.edge, forward)];
                walk.extend(rise_at(end).map(|r| (r, true)));
                walk.push((copy, !forward));
                walk.extend(rise_at(start).map(|r| (r, false)));
                bounds.push(Bound::Edges(walk));
            }
            let along_natural = forward == p.geometry.natural_forward;
            if !along_natural {
                for b in &mut bounds {
                    if let Bound::Edges(uses) = b {
                        reverse(uses);
                    }
                }
            }
            let wall = self.add_face(origin, surface, bounds, Some(0), along_natural)?;
            walls.push((wall, along_natural));
        }
        Ok((walls, highest))
    }
}

#[cfg(test)]
mod tests {
    use solidcore_record::brep::{Frame, Surface};

    use super::*;

    #[test]
    fn competing_floors_cannot_build_walls_from_the_same_edge() {
        for depths in [[0.45, 0.8], [0.8, 0.45]] {
            let mut asm = Assembly::new(1e-5, None);
            let vertex = asm.add_vertex([2.0, 0.0, 0.0]).unwrap();
            let circle = BCurve::Circle { frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 2.0 };
            let (edge, _) = asm.add_edge(1, circle, [0.0, std::f64::consts::TAU], [vertex; 2]).unwrap();
            let mut shell = Vec::new();
            for (slot, depth) in depths.into_iter().enumerate() {
                let floor = Surface::Plane { origin: [0.0, 0.0, -depth], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
                let bounds = vec![Bound::Edges(vec![(edge, slot == 0)])];
                let face = asm.add_face(slot as u64 + 2, floor, bounds, Some(0), true).unwrap();
                shell.push((face, true));
            }
            let uses = HashMap::from([(edge, vec![0, 1])]);
            assert!(asm.plan_walls(0, &uses).unwrap().is_some());
            assert!(asm.plan_walls(1, &uses).unwrap().is_some());
            assert_eq!(asm.rebuild_missing_walls(std::slice::from_mut(&mut shell)).unwrap(), (0, 0.0));
            assert_eq!((asm.faces.len(), asm.edges.len(), asm.vertices.len()), (2, 1, 1));
        }
    }
}
