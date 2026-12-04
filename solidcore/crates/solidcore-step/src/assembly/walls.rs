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

use crate::vec::Vec3Geom as _;
use std::collections::HashMap;

use crate::kernel::{CurveEval, SurfaceEval};
use solidcore_ops::pcurve;
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve as BCurve, Frame, Surface as BSurface};

use super::{Assembly, Bound, EdgeB, MAX_TOLERANCE, R, index, plane_frame, reverse};

/// The highest wall (mm) rebuilt between a floor and the edges it was given: a step a few mm
/// deep at most. An edge further off its face is no missing wall, and the face keeps its refusal.
pub(crate) const MAX_WALL_HEIGHT: f64 = 5.0;
/// The cosine of the least angle (45°) a rebuilt wall makes with the face whose edge it starts
/// from: a step's wall meets the face above it at a crease, never carrying on its surface.
const MIN_WALL_ANGLE_COS: f64 = std::f64::consts::FRAC_1_SQRT_2;
/// Points measured along an arc for its gap to the floor and the order of its moved points.
const ARC_SAMPLES: usize = 64;

/// How one edge's wall is swept.
enum Sweep {
    /// A plane: a line, or an arc in a plane that holds the floor's normal. The moved edge is the
    /// line between the moved ends.
    Flat,
    /// A cylinder about the floor's normal through an arc about it: the moved edge is the arc
    /// moved along the normal.
    Round { centre: Vec3, x: Vec3, y: Vec3, radius: f64 },
}

/// One edge of the floor to be given a wall: the use's loop and place in it, the edge, how its
/// wall is swept, and where it lies furthest off the floor (its parameter).
struct Planned {
    bound: usize,
    place: usize,
    edge: u32,
    along: bool,
    sweep: Sweep,
    furthest: f64,
}

/// `p` moved along unit `n` onto the plane through `o` normal to it, and how far it moved.
fn onto(p: Vec3, o: Vec3, n: Vec3) -> (Vec3, f64) {
    let h = (p - o).dot(n);
    (p - n * h, h)
}

fn p3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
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
        let (mut built, mut highest) = (0usize, 0.0f64);
        for fi in 0..self.faces.len() {
            let Some(plan) = self.plan_walls(fi, &uses)? else { continue };
            let Some((si, side)) =
                shells.iter().enumerate().find_map(|(si, s)| s.iter().find(|(f, _)| *f as usize == fi).map(|&(_, side)| (si, side)))
            else {
                continue;
            };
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
                let Ok(curve) = CurveEval::new(&edge.curve) else { return Ok(None) };
                let [t0, t1] = edge.interval;
                // How far the edge lies off the plane, and where furthest.
                let (mut gap, mut furthest, mut side) = (0.0f64, t0, 0.0f64);
                for k in 0..=ARC_SAMPLES {
                    let t = t0 + (t1 - t0) * k as f64 / ARC_SAMPLES as f64;
                    let Some(p) = curve.point(t) else { return Ok(None) };
                    let h = (p - o).dot(n);
                    if !h.is_finite() {
                        return Ok(None);
                    }
                    if h.abs() > gap {
                        (gap, furthest, side) = (h.abs(), t, h);
                    }
                }
                // Covered by a tolerance as it is: no wall.
                if !(pcurve::SURFACE_GAP_MARGIN * gap > MAX_TOLERANCE) {
                    continue;
                }
                let others: Vec<usize> = uses.get(&e).into_iter().flatten().copied().filter(|g| *g != fi).collect();
                let used_once = uses.get(&e).is_some_and(|u| u.iter().filter(|g| **g == fi).count() == 1);
                if gap > MAX_WALL_HEIGHT || gap <= 100.0 * self.tol || others.len() != 1 || !used_once {
                    return Ok(None);
                }
                let Some(sweep) = self.sweep(edge, &curve, o, n, side)? else { return Ok(None) };
                // The wall stands across the other face, as a step's does: one that would only
                // carry that face's own surface on past the edge (a lid lying off the rim of its
                // wall) is no step, and the floor keeps its refusal.
                let Some(&other) = others.first() else { return Ok(None) };
                if !self.stands_across(other, &curve, furthest, &sweep, n)? {
                    return Ok(None);
                }
                plan.push(Planned { bound: bi, place, edge: e, along, sweep, furthest });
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

    /// Whether the wall `sweep` makes from the edge on `curve` to the plane of unit normal `n`
    /// stands at least 45° ([`MIN_WALL_ANGLE_COS`]) off face `g` where the edge lies furthest off the floor
    /// (at `t`), the edge lying on `g`'s surface there; false where it does not, or where that
    /// can't be measured.
    fn stands_across(&self, g: usize, curve: &CurveEval, t: f64, sweep: &Sweep, n: Vec3) -> R<bool> {
        let face = self.faces.get(g).ok_or("face reference")?;
        let Ok(surface) = SurfaceEval::new(&face.surface) else { return Ok(false) };
        let Some((at, d)) = curve.derivs(t) else { return Ok(false) };
        let wall = match sweep {
            Sweep::Flat => d.cross(n),
            Sweep::Round { centre, x, y, .. } => {
                let z = x.cross(*y);
                (at - *centre) - z * (at - *centre).dot(z)
            }
        };
        let Some(wall) = wall.normalized() else { return Ok(false) };
        let Some([u, v]) = surface.project(at, None, f64::INFINITY) else { return Ok(false) };
        let Some((on, su, sv)) = surface.derivs(u, v) else { return Ok(false) };
        let Some(normal) = su.cross(sv).normalized() else { return Ok(false) };
        if on.dist(at) > MAX_TOLERANCE {
            return Ok(false);
        }
        Ok(normal.dot(wall).abs() <= MIN_WALL_ANGLE_COS)
    }

    /// Where vertex `v` moves along unit `n` onto the plane through `o`, when it lies off it by
    /// more than its tolerance.
    fn moves(&self, v: u32, o: Vec3, n: Vec3) -> R<Option<Vec3>> {
        let x = self.vertices.get(v as usize).ok_or("vertex reference")?;
        let (q, h) = onto(super::v3(x.point), o, n);
        Ok((h.abs() > x.tolerance.max(self.tol)).then_some(q))
    }

    /// How the edge's wall to the plane through `o` (unit normal `n`) is swept, the edge lying on
    /// the side `side` of it: `None` where it is no line or arc that moves onto the plane as one.
    fn sweep(&self, edge: &EdgeB, curve: &CurveEval, o: Vec3, n: Vec3, side: f64) -> R<Option<Sweep>> {
        let [t0, t1] = edge.interval;
        let reach = self.tol;
        match &edge.curve {
            BCurve::Line { .. } => {
                let (Some(a), Some(b)) = (curve.point(t0), curve.point(t1)) else { return Ok(None) };
                let ((pa, _), (pb, _)) = (onto(a, o, n), onto(b, o, n));
                Ok((pa.dist(pb) > 10.0 * reach).then_some(Sweep::Flat))
            }
            BCurve::Circle { frame, radius } => {
                let (x, y) = (super::v3(frame.x_axis), super::v3(frame.y_axis));
                let Some(z) = x.cross(y).normalized() else { return Ok(None) };
                let centre = super::v3(frame.origin);
                if z.cross(n).len() * radius <= reach {
                    // About the normal: a round wall, the whole arc as far off as its centre.
                    let h = (centre - o).dot(n);
                    if (h.abs() - side.abs()).abs() > reach {
                        return Ok(None);
                    }
                    return Ok(Some(Sweep::Round { centre, x, y, radius: *radius }));
                }
                if z.dot(n).abs() * radius > reach {
                    return Ok(None);
                }
                // In a plane that holds the normal: it moves onto a line, which must run one way
                // only (an arc moved onto its chord, not folded back over it).
                let (Some(a), Some(b)) = (curve.point(t0), curve.point(t1)) else { return Ok(None) };
                let ((pa, _), (pb, _)) = (onto(a, o, n), onto(b, o, n));
                let Some(u) = (pb - pa).normalized() else { return Ok(None) };
                if pa.dist(pb) <= 10.0 * reach {
                    return Ok(None);
                }
                let mut last = -reach;
                for k in 0..=ARC_SAMPLES {
                    let t = t0 + (t1 - t0) * k as f64 / ARC_SAMPLES as f64;
                    let Some(p) = curve.point(t) else { return Ok(None) };
                    let s = (onto(p, o, n).0 - pa).dot(u);
                    if s < last - reach {
                        return Ok(None);
                    }
                    last = last.max(s);
                }
                Ok(Some(Sweep::Flat))
            }
            _ => Ok(None),
        }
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
                        let copy = self.add_vertex(p3(q))?;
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
            let (curve, interval) = match &p.sweep {
                Sweep::Flat => (BCurve::Line { start: a, end: b }, [0.0, 1.0]),
                Sweep::Round { centre, x, y, radius } => {
                    let (c, h) = onto(*centre, o, n);
                    highest = highest.max(h.abs());
                    (BCurve::Circle { frame: Frame { origin: p3(c), x_axis: p3(*x), y_axis: p3(*y) }, radius: *radius }, edge.interval)
                }
            };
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
            // Its outside: along the edge as the wall runs, the floor on the left.
            let curve = CurveEval::new(&edge.curve).map_err(|m| format!("face #{origin}: a wall's edge: {m}"))?;
            let (at, d) = curve.derivs(p.furthest).ok_or_else(|| format!("face #{origin}: a wall's edge has no tangent"))?;
            let (_, h) = onto(at, o, n);
            highest = highest.max(h.abs());
            let tangent = if forward { d } else { d * -1.0 };
            let inward = n * -h.signum();
            let out = tangent.cross(inward).normalized().ok_or_else(|| format!("face #{origin}: a wall along its floor's normal"))?;
            let (surface, natural) = match &p.sweep {
                Sweep::Flat => {
                    let u = tangent.normalized().ok_or_else(|| format!("face #{origin}: a wall's edge has no tangent"))?;
                    let v = out.cross(u);
                    (BSurface::Plane { origin: p3(at), u_axis: p3(u), v_axis: p3(v) }, out)
                }
                Sweep::Round { centre, x, y, radius } => {
                    let z = x.cross(*y);
                    let radial = (at - *centre) - z * (at - *centre).dot(z);
                    (BSurface::Cylinder { frame: Frame { origin: p3(*centre), x_axis: p3(*x), y_axis: p3(*y) }, radius: *radius }, radial)
                }
            };
            let along_natural = out.dot(natural) > 0.0;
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
