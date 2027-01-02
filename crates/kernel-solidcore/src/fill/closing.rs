//! The bodies a patch's loop runs over where edges of several lie together at a pick (#46229).
//!
//! A pick is the nearest body's ([`super::loop_owners`]). A sheet that stands on part of a wall's
//! edge has an edge in the same place, just as near, and nothing but the order of the bodies tells
//! the two apart there. The loop does: edges of the other picks go on from both ends of the wall's
//! edge, and from the sheet's corners none do. And a sheet that bends round a corner of the loop can
//! run all along one wall's edge, but it splits the next wall's where it ends. The edges are weighed
//! by their polylines, which a body another kernel holds has too.

use cad_geom::vec_geom::polyline_distance;
use solidcore_record::Vec3;
use solidcraft_geom::mesh_distance::closest_on_segments;
use solidcraft_geom::prelude::*;

use super::{loop_owners, pick_drawn, pick_owner, pick_reach};
use crate::body::Body;

/// Most edges weighed, each against every other. With more, the loop is left to the nearest bodies.
const MAX_EDGES: usize = 500;

/// Most choices of the picks' bodies that close no loop before a search is given up.
const MAX_DEAD_ENDS: usize = 200;

/// An edge a pick may be on.
struct Edge {
    pick: usize,
    body: usize,
    index: usize,
    /// The edge's polyline from its point nearest the pick to its one end and to its other.
    ways: [Vec<Vec3>; 2],
    /// How far the pick is from it.
    off: f64,
    /// How far the polyline may lie from the edge.
    drawn: f64,
    /// The ends of the bodies' edges that lie on it, each with its body: where sewing that body to
    /// this one splits it.
    corners: Vec<(usize, Vec3)>,
}

impl Edge {
    fn is_near(&self, p: Vec3, tol: f64) -> bool {
        self.ways.iter().any(|way| polyline_distance(p, way) <= tol)
    }

    /// Whether the two lie together at the pick of this one.
    fn is_along(&self, other: &Edge) -> bool {
        self.ways[0].first().is_some_and(|at| other.is_near(*at, self.drawn + other.drawn))
    }

    fn is_closed(&self) -> bool {
        let [a, z] = &self.ways;
        a.last().zip(z.last()).is_some_and(|(a, z)| a.dist(*z) <= self.drawn)
    }

    /// Whether the loop goes on along `next` from the end of this edge's `way`: at a corner they
    /// share, or where an end of one lies on the other, which runs on past it. Two edges that lie
    /// together at the pick of either are one stretch of the loop, and neither goes on from the
    /// other; nor where each has an end on the other, as they lie together between the two.
    fn goes_on(&self, way: &[Vec3], next: &Edge) -> bool {
        if self.pick == next.pick || (self.body, self.index) == (next.body, next.index) {
            return false;
        }
        let tol = self.drawn + next.drawn;
        let Some(&end) = way.last() else { return false };
        let ends = || next.ways.iter().filter_map(|w| w.last());
        let at_a_corner = ends().any(|e| e.dist(end) <= tol);
        let (next_runs_past, runs_past_next) = (next.is_near(end, tol), ends().any(|e| polyline_distance(*e, way) <= tol));
        let meet = at_a_corner || next_runs_past != runs_past_next;
        meet && !self.is_along(next) && !next.is_along(self)
    }

    /// Those of `ends` (each with its body) that lie on this edge.
    fn corners_among(&self, ends: &[(usize, Vec3)]) -> Vec<(usize, Vec3)> {
        let Some(&at) = self.ways[0].first() else { return Vec::new() };
        let tol = 2.0 * self.drawn;
        // No point of the edge is farther from `at` than the farthest point of its polyline.
        let reach = self.ways.iter().flatten().map(|p| p.dist(at)).fold(tol, |far, d| far.max(d + tol));
        ends.iter().filter(|(_, end)| end.dist(at) <= reach && self.is_near(*end, tol)).copied().collect()
    }

    /// The ends of the piece of this edge that the pick is on, once the edge is split by sewing the
    /// bodies `parts`. A pick at the edge's own end is on the piece that starts there.
    fn piece(&self, parts: &[usize]) -> Option<[Vec3; 2]> {
        let at = *self.ways[0].first()?;
        let beside = |p: Vec3| p.dist(at) <= 2.0 * self.drawn;
        let at_its_end = self.ways.iter().any(|way| way.last().is_some_and(|end| beside(*end)));
        let splits = |c: &&(usize, Vec3)| parts.contains(&c.0) && !(at_its_end && beside(c.1));
        let first_on = |w: &[Vec3]| {
            let &[a, b] = w else { return None };
            let on = self.corners.iter().filter(splits).map(|(_, c)| *c).filter(|c| c.dist_to_segment(a, b) <= 2.0 * self.drawn);
            let along = |c: Vec3| closest_on_segments(c, c, a, b).1.dist(a);
            on.min_by(|c, d| along(*c).total_cmp(&along(*d)))
        };
        let end = |way: &[Vec3]| way.windows(2).find_map(first_on).or(way.last().copied());
        let [from, to] = &self.ways;
        Some([end(from)?, end(to)?])
    }
}

/// `line` from its point nearest `p` to its start and to its end, where it comes within `reach` of
/// `p`, and how far from `p` that is.
fn ways_from(p: Vec3, line: &[Vec3], reach: f64) -> Option<([Vec<Vec3>; 2], f64)> {
    let foot = |(k, w): (usize, &[Vec3])| {
        let &[a, b] = w else { return None };
        let at = closest_on_segments(p, p, a, b).1;
        Some((k, at, p.dist(at)))
    };
    let (k, at, off) = line.windows(2).enumerate().filter_map(foot).filter(|(.., d)| *d <= reach).min_by(|a, b| a.2.total_cmp(&b.2))?;
    let (before, after) = line.split_at(k + 1);
    let way = |rest: Vec<Vec3>| std::iter::once(at).chain(rest).collect();
    Some(([way(before.iter().rev().copied().collect()), way(after.to_vec())], off))
}

/// Whether the loop closes along those of `edges` that are `kept`, for its `picks` picks, once the
/// bodies `parts` are sewn together: each pick is on one piece of its nearest edge, and every end of
/// these pieces has to be the end of one other.
fn closes(edges: &[Edge], kept: &[bool], picks: usize, parts: &[usize]) -> bool {
    let mut pieces: Vec<(&Edge, [Vec3; 2])> = Vec::new();
    for pick in 0..picks {
        let of_the_pick = edges.iter().zip(kept).filter(|(e, kept)| **kept && e.pick == pick).map(|(e, _)| e);
        let Some(edge) = of_the_pick.min_by(|a, b| a.off.total_cmp(&b.off)) else { return false };
        let Some([from, to]) = edge.piece(parts) else { return false };
        let is_the_same = |(other, [a, z]): &(&Edge, [Vec3; 2])| {
            let meet = |p: Vec3, q: Vec3| p.dist(q) <= edge.drawn + other.drawn;
            edge.is_along(other) && (meet(from, *a) && meet(to, *z) || meet(from, *z) && meet(to, *a))
        };
        if !pieces.iter().any(is_the_same) {
            pieces.push((edge, [from, to]));
        }
    }
    let ends: Vec<(Vec3, f64)> = pieces.iter().flat_map(|(e, ends)| ends.map(|end| (end, e.drawn))).collect();
    ends.iter().all(|(p, off)| ends.iter().filter(|(q, too)| p.dist(*q) <= off + too).count() == 2)
}

/// The bodies (indices into `bodies`) a patch on the loop picked at `at` is filled on
/// ([`super::patch_loops_across_with`]): those nearest the picks ([`super::patch_parts`]), or where
/// these close no loop, others that it closes along.
pub fn patched_bodies(bodies: &[&Body], at: &[Vec3]) -> Vec<usize> {
    closing_patch_parts(bodies, at).or_else(|| loop_owners(bodies, at)).unwrap_or_else(|| vec![0])
}

/// The bodies (indices into `bodies`, in order) the loop picked at `at` closes along, where those
/// nearest the picks ([`super::patch_parts`]), sewn together, close none. `None` where these close
/// one as far as their edges tell, and where no others do.
///
/// An edge stays in question while edges of other picks go on from both its ends, or while it is
/// closed in itself. Where a pick is left with edges of several bodies, the first body's is tried
/// first, then those of bodies another pick is on alone, then the others, each in the bodies' order.
/// The bodies are chosen one at a time for all the picks, and then, if that finds none, pick by pick.
pub(super) fn closing_patch_parts(bodies: &[&Body], at: &[Vec3]) -> Option<Vec<usize>> {
    if bodies.len() < 2 || at.len() > MAX_EDGES {
        return None;
    }
    // Each body's edges drawn once, where a pick may be on one. The first is sewn in on any terms.
    let drawn_near_a_pick = |(k, b): (usize, &&Body)| {
        let near = k == 0 || at.iter().any(|p| b.edges_may_reach(*p, pick_reach(b)));
        if near { b.edge_polylines(pick_drawn(b)).unwrap_or_default() } else { Vec::new() }
    };
    let lines: Vec<Vec<Vec<Vec3>>> = bodies.iter().enumerate().map(drawn_near_a_pick).collect();
    let (mut edges, mut nearest): (Vec<Edge>, Vec<usize>) = (Vec::new(), Vec::new());
    for (pick, p) in at.iter().enumerate() {
        let (owner, off) = pick_owner(bodies, |k| Body::nearest_edge_on_lines(lines.get(k)?, *p).map(|(_, d)| d))?;
        // As near as the owner's edge, but for how far the two polylines may lie from their edges.
        let off = off + pick_drawn(bodies.get(owner)?);
        for (body, (b, lines)) in bodies.iter().zip(&lines).enumerate() {
            let drawn = pick_drawn(b);
            let reach = (off + drawn).min(pick_reach(b));
            let on = |(index, line): (usize, &Vec<Vec3>)| {
                let (ways, off) = ways_from(*p, line, reach)?;
                Some(Edge { pick, body, index, ways, off, drawn, corners: Vec::new() })
            };
            edges.extend(lines.iter().enumerate().filter_map(on));
        }
        if edges.len() > MAX_EDGES {
            return None;
        }
        nearest.push(owner);
    }
    let ends_of = |(k, lines): (usize, &Vec<Vec<Vec3>>)| -> Vec<(usize, Vec3)> {
        lines.iter().flat_map(|line| line.first().into_iter().chain(line.last())).map(|end| (k, *end)).collect()
    };
    let ends: Vec<(usize, Vec3)> = lines.iter().enumerate().flat_map(ends_of).collect();
    for e in &mut edges {
        e.corners = e.corners_among(&ends);
    }
    let of_the_nearest: Vec<bool> = edges.iter().map(|e| nearest.get(e.pick) == Some(&e.body)).collect();
    nearest.push(0);
    if closes(&edges, &of_the_nearest, at.len(), &nearest) {
        return None;
    }
    let from = |e: &Edge, way: &[Vec3]| (0..edges.len()).filter(|k| edges.get(*k).is_some_and(|next| e.goes_on(way, next))).collect();
    let next: Vec<[Vec<usize>; 2]> = edges.iter().map(|e| e.ways.each_ref().map(|way| from(e, way))).collect();
    // The edges of `kept` left once those no other goes on from are out; `None` with none left for a pick.
    let closing = |mut kept: Vec<bool>| -> Option<Vec<bool>> {
        loop {
            let goes_round = |((e, next), kept_too): ((&Edge, &[Vec<usize>; 2]), &bool)| {
                *kept_too && (e.is_closed() || next.iter().all(|way| way.iter().any(|k| kept.get(*k) == Some(&true))))
            };
            let left: Vec<bool> = edges.iter().zip(&next).zip(&kept).map(goes_round).collect();
            if !(0..at.len()).all(|pick| edges.iter().zip(&left).any(|(e, left)| *left && e.pick == pick)) {
                return None;
            }
            if left == kept {
                return Some(left);
            }
            kept = left;
        }
    };
    // The bodies each pick's edges left are on, in order.
    let on_each = |kept: &[bool]| -> Vec<Vec<usize>> {
        let mut on = vec![Vec::new(); at.len()];
        for (e, _) in edges.iter().zip(kept).filter(|(_, kept)| **kept) {
            if let Some(bodies) = on.get_mut(e.pick).filter(|bodies| bodies.last() != Some(&e.body)) {
                bodies.push(e.body);
            }
        }
        on
    };
    let search = |body_by_body: bool| -> Option<Vec<usize>> {
        // The choices still to be looked at, the next one last.
        let mut open = vec![vec![true; edges.len()]];
        let mut dead_ends = 0;
        while dead_ends < MAX_DEAD_ENDS {
            let Some(kept) = closing(open.pop()?) else {
                dead_ends += 1;
                continue;
            };
            let on = on_each(&kept);
            let several = || on.iter().enumerate().filter(|(_, bodies)| bodies.len() > 1);
            let Some((pick, bodies_there)) = several().find(|(_, bodies)| bodies.first() == Some(&0)).or_else(|| several().next()) else {
                let mut parts = on.concat();
                parts.sort_unstable();
                parts.dedup();
                if closes(&edges, &kept, at.len(), &parts) {
                    return Some(parts);
                }
                dead_ends += 1;
                continue;
            };
            let likely = |body: &usize| *body == 0 || on.iter().any(|others| others[..] == [*body]);
            let (first, then): (Vec<usize>, Vec<usize>) = bodies_there.iter().copied().partition(likely);
            let mut in_turn = first.into_iter().chain(then);
            let those = |stays: &dyn Fn(&Edge) -> bool| -> Vec<bool> { edges.iter().zip(&kept).map(|(e, kept)| *kept && stays(e)).collect() };
            if body_by_body {
                // Each pick the body has an edge left at is on it, or none is.
                let body = in_turn.next()?;
                let is_at = |pick: usize| on.get(pick).is_some_and(|bodies| bodies.contains(&body));
                open.push(those(&|e: &Edge| e.body != body));
                open.push(those(&|e: &Edge| e.body == body || !is_at(e.pick)));
            } else {
                open.extend(in_turn.rev().map(|body| those(&|e: &Edge| e.pick != pick || e.body == body)));
            }
        }
        None
    };
    // A body splits the walls it ends on whichever pick it is sewn in for. Pick by pick, one bent
    // round many corners is sewn in again for every choice of the picks along it, twice as many
    // with each corner. Body by body, one that is a wall of the loop and lies on part of the next
    // wall takes the pick there too, and may end where only that wall's own edge goes on.
    search(true).or_else(|| search(false))
}

#[cfg(test)]
mod tests {
    use solidcore_record::brep as b;
    use solidcore_record::{Plane, Seg2, Vec2};

    use super::*;
    use crate::bridge::Continuity;
    use crate::fill::{PatchReport, PatchSpec, patch_edges_across, patch_edges_report, patch_loops_across_with};
    use crate::{Result, extrude_sheet, measure, stitch};

    /// The surface one sketch segment makes, extruded from `z[0]` up to `z[1]`.
    fn standing(seg: Seg2, z: [f64; 2]) -> Body {
        extrude_sheet(&Plane::XY, &[vec![seg]], z[0], z[1]).unwrap()
    }

    fn wall(a: [f64; 2], b: [f64; 2], z: [f64; 2]) -> Body {
        standing(Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }, z)
    }

    /// A wall on the circle of radius 10 about the origin, from the angle `start` round by `sweep` (degrees).
    fn round(start: f64, sweep: f64, z: [f64; 2]) -> Body {
        let [start, sweep] = [start, sweep].map(f64::to_radians);
        standing(Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start, sweep }, z)
    }

    /// Four walls, each a surface of its own, 17 high round 44 × 28 (1232 mm²), and the middles of
    /// their top edges. The last stands on x = 0.
    fn box_walls() -> ([Body; 4], [Vec3; 4]) {
        let z = [0.0, 17.0];
        let walls = [
            wall([0.0, 0.0], [44.0, 0.0], z),
            wall([44.0, 0.0], [44.0, 28.0], z),
            wall([44.0, 28.0], [0.0, 28.0], z),
            wall([0.0, 28.0], [0.0, 0.0], z),
        ];
        (walls, [[22.0, 0.0], [44.0, 14.0], [22.0, 28.0], [0.0, 14.0]].map(|[x, y]| Vec3::new(x, y, 17.0)))
    }

    /// A surface 9 high that stands on the last wall's top edge from y = 6 to y = 21.
    fn flap() -> Body {
        wall([0.0, 6.0], [0.0, 21.0], [17.0, 26.0])
    }

    /// A surface 9 high that stands on the walls' top edges along `points`.
    fn bent(points: &[[f64; 2]]) -> Body {
        let side = |w: &[[f64; 2]]| Seg2::Line { a: Vec2::new(w[0][0], w[0][1]), b: Vec2::new(w[1][0], w[1][1]) };
        extrude_sheet(&Plane::XY, &[points.windows(2).map(side).collect()], 17.0, 26.0).unwrap()
    }

    fn patches(bodies: &[&Body], at: &[Vec3], spec: &PatchSpec) -> Result<Vec<(Body, PatchReport)>> {
        patch_loops_across_with(bodies, at, spec, patch_edges_across, |parts| stitch(parts, 0.0))
    }

    /// The area of the one patch made on `bodies`, one flat face for a plain one.
    fn filled(what: &str, bodies: &[&Body], at: &[Vec3], spec: &PatchSpec) -> f64 {
        let made = patches(bodies, at, spec).unwrap_or_else(|e| panic!("{what}: {e}"));
        let [(lid, _)] = &made[..] else { panic!("{what}: {} patches", made.len()) };
        assert!(lid.is_surface() && lid.face_count() == 1, "{what}: {} faces", lid.face_count());
        let flat = matches!(lid.record().faces[0].surface, b::Surface::Plane { .. });
        assert!(flat || !spec.is_plain(), "{what}: the loop's plane");
        measure(lid).unwrap().area
    }

    /// `bodies` with each of them first in turn, the others in their order after it.
    fn each_first<'a>(bodies: &[&'a Body]) -> Vec<Vec<&'a Body>> {
        (0..bodies.len()).map(|k| bodies[k..].iter().chain(&bodies[..k]).copied().collect()).collect()
    }

    /// A surface that stands on part of a wall's edge has an edge as near the wall's pick. The loop
    /// goes on from the wall's edge and not from that surface's, so it is filled on the four walls,
    /// whichever body comes first: 44 × 28 = 1232 mm² (#46229).
    #[test]
    fn a_loop_closes_along_the_wall_and_not_the_surface_standing_on_it() {
        let ([a, b, c, d], tops) = box_walls();
        let flap = flap();
        // One that stands from the wall's corner, a second one on another wall, and a wall that runs on past its
        // corner to y = 40.
        let from_the_corner = wall([0.0, 0.0], [0.0, 21.0], [17.0, 26.0]);
        let other = wall([44.0, 10.0], [44.0, 20.0], [17.0, 22.0]);
        let longer = wall([0.0, 40.0], [0.0, 0.0], [0.0, 17.0]);
        // The wall in two that meet at y = 14, with a surface in two that meet at y = 18 on the whole of it.
        let below = [[28.0, 14.0], [14.0, 0.0]].map(|[from, to]| wall([0.0, from], [0.0, to], [0.0, 17.0]));
        let above = [[28.0, 18.0], [18.0, 0.0]].map(|[from, to]| wall([0.0, from], [0.0, to], [17.0, 22.0]));
        let more = |ys: &[f64]| tops.iter().copied().chain(ys.iter().map(|y| Vec3::new(0.0, *y, 17.0))).collect::<Vec<_>>();
        // The picks 0.3 into the loop, as where a feature before the patch built the walls 0.3 further out.
        let moved = [[22.0, 0.3], [43.7, 14.0], [22.0, 27.7], [0.3, 14.0]].map(|[x, y]| Vec3::new(x, y, 17.0));
        let halves = [tops[0], tops[1], tops[2], Vec3::new(0.0, 22.0, 17.0), Vec3::new(0.0, 5.0, 17.0)];
        // A surface on the whole of the wall in halves, and one on the first wall that ends 1 beside its pick.
        let whole = wall([0.0, 28.0], [0.0, 0.0], [17.0, 26.0]);
        let beside = wall([6.0, 0.0], [21.0, 0.0], [17.0, 26.0]);
        let cases: [(&str, Vec<&Body>, Vec<Vec3>); 10] = [
            ("one pick a wall", vec![&flap, &a, &b, &c, &d], tops.to_vec()),
            ("the wall picked beside it too", vec![&flap, &a, &b, &c, &d], more(&[25.0])),
            ("two picks where both lie", vec![&flap, &a, &b, &c, &d], more(&[9.0])),
            ("picks beside the edges", vec![&flap, &a, &b, &c, &d], moved.to_vec()),
            ("from the corner", vec![&from_the_corner, &a, &b, &c, &d], tops.to_vec()),
            ("on two walls", vec![&flap, &other, &a, &b, &c, &d], tops.to_vec()),
            ("a wall past its corner", vec![&flap, &a, &b, &c, &longer], tops.to_vec()),
            ("in halves", vec![&below[0], &above[1], &below[1], &above[0], &a, &b, &c], halves.to_vec()),
            ("one surface on both halves", vec![&a, &other, &b, &c, &below[0], &whole, &below[1]], halves.to_vec()),
            ("beside the pick", vec![&beside, &a, &b, &c, &d], tops.to_vec()),
        ];
        for (what, bodies, at) in &cases {
            for (k, bodies) in each_first(bodies).iter().enumerate() {
                let area = filled(&format!("{what}, body {k} first"), bodies, at, &PatchSpec::default());
                assert!((area - 1232.0).abs() < 1e-9, "{what}, body {k} first: {area}");
            }
        }
        // The wall's pick first, which is the one the body is found by.
        let wall_first = [tops[3], tops[0], tops[1], tops[2]];
        let area = filled("the wall picked first", &[&flap, &a, &b, &c, &d], &wall_first, &PatchSpec::default());
        assert!((area - 1232.0).abs() < 1e-9, "the wall picked first: {area}");
        assert_eq!(closing_patch_parts(&[&flap, &a, &b, &c, &d], &tops), Some(vec![1, 2, 3, 4]));
        assert_eq!(closing_patch_parts(&[&a, &b, &c, &d, &flap], &tops), None, "the nearest ones close it");
        // Both halves close it, and it stays on the one that comes first.
        let lower_first = [&below[1], &above[0], &a, &b, &c, &below[0], &above[1]];
        assert_eq!(closing_patch_parts(&lower_first, &halves), Some(vec![0, 2, 3, 4, 5]));
    }

    /// A surface bent round a corner of the loop runs all along one wall's edge and ends partway
    /// along the next one's, which it splits once it is sewn in. The loop is filled on the walls,
    /// each its own body or stitched to one, whichever body comes first: 1232 mm² (#46229).
    #[test]
    fn a_loop_closes_along_the_walls_and_not_a_surface_bent_round_a_corner() {
        let ([a, b, c, d], tops) = box_walls();
        let stitched = stitch(&[&a, &b, &c, &d], 0.0).unwrap();
        let round_one = bent(&[[44.0, 0.0], [0.0, 0.0], [0.0, 21.0]]);
        let round_two = bent(&[[36.0, 28.0], [0.0, 28.0], [0.0, 0.0], [16.0, 0.0]]);
        for (what, standing) in [("one corner", &round_one), ("two corners", &round_two)] {
            for bodies in [vec![standing, &a, &b, &c, &d], vec![standing, &stitched]] {
                for (k, bodies) in each_first(&bodies).iter().enumerate() {
                    let what = format!("{what}, {} bodies, body {k} first", bodies.len());
                    let area = filled(&what, bodies, &tops, &PatchSpec::default());
                    assert!((area - 1232.0).abs() < 1e-9, "{what}: {area}");
                    let walls: Vec<usize> = (0..bodies.len()).filter(|k| !std::ptr::eq(bodies[*k], standing)).collect();
                    let mut on = patched_bodies(bodies, &tops);
                    on.sort_unstable();
                    assert_eq!(on, walls, "{what}");
                }
            }
        }
        // With no wall of its own on that side, the bent surface is one of the loop's, and both pieces
        // of the wall it splits have to be picked, as before.
        let both = [&tops[..], &[Vec3::new(0.0, 25.0, 17.0)]].concat();
        for bodies in each_first(&[&round_one, &b, &c, &d]) {
            assert_eq!(closing_patch_parts(&bodies, &both), None);
            let area = filled("both pieces", &bodies, &both, &PatchSpec::default());
            assert!((area - 1232.0).abs() < 1e-9, "both pieces: {area}");
            let e = patches(&bodies, &tops, &PatchSpec::default()).map(|made| made.len()).unwrap_err();
            assert!(e.to_string().contains("the edges do not form a closed loop"), "{e}");
        }
    }

    /// A surface bent round nine of a loop's ten corners is as near as the wall at every pick, and
    /// ends partway along a wall. The loop is filled on the walls, each its own body or stitched to
    /// one, with one such surface or two and whichever body comes first. Four steps, 10 wide each:
    /// 400 + 300 + 200 + 100 = 1000 mm² (#46229).
    #[test]
    fn a_loop_closes_along_the_walls_and_not_surfaces_bent_round_many_corners() {
        let treads = [[40.0, 0.0], [40.0, 10.0], [30.0, 10.0], [30.0, 20.0], [20.0, 20.0], [20.0, 30.0], [10.0, 30.0], [10.0, 40.0]];
        let corners = [&[[0.0, 0.0]][..], &treads, &[[0.0, 40.0]]].concat();
        let sides: Vec<[[f64; 2]; 2]> = (0..10).map(|k| [corners[k], corners[(k + 1) % 10]]).collect();
        let walls: Vec<Body> = sides.iter().map(|[from, to]| wall(*from, *to, [0.0, 17.0])).collect();
        let tops: Vec<Vec3> = sides.iter().map(|[a, b]| Vec3::new(0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 17.0)).collect();
        let walls: Vec<&Body> = walls.iter().collect();
        let stitched = stitch(&walls, 0.0).unwrap();
        // One starts at the first corner and the other partway along the first wall; both end partway along the last.
        let from_the_corner = bent(&[&corners[..], &[[0.0, 12.0]]].concat());
        let past_the_corner = bent(&[&[[5.0, 0.0]][..], &corners[1..], &[[0.0, 8.0]]].concat());
        let (one, two) = ([&from_the_corner], [&from_the_corner, &past_the_corner]);
        for standing in [&one[..], &two[..]] {
            for walls in [&walls[..], &[&stitched]] {
                for (k, bodies) in each_first(&[standing, walls].concat()).iter().enumerate() {
                    let what = format!("{} surfaces on {} bodies, body {k} first", standing.len(), walls.len());
                    let area = filled(&what, bodies, &tops, &PatchSpec::default());
                    assert!((area - 1000.0).abs() < 1e-9, "{what}: {area}");
                    let is_standing = |k: &usize| standing.iter().any(|s| std::ptr::eq(bodies[*k], *s));
                    let on = patched_bodies(bodies, &tops);
                    assert!(on.len() == walls.len() && !on.iter().any(is_standing), "{what}: {on:?}");
                }
            }
        }
    }

    /// A bent surface that is a wall of the loop ends partway along the next wall, and both pieces
    /// of that one are picked. Where it ends, another starts, bent round the next corner, which no
    /// loop closes with. The loop is filled without that one, whichever body comes first: 1232 mm².
    #[test]
    fn a_wall_is_picked_on_both_pieces_where_two_bent_surfaces_meet_on_it() {
        let ([_, b, c, d], tops) = box_walls();
        let in_a_walls_place = bent(&[[44.0, 0.0], [0.0, 0.0], [0.0, 21.0]]);
        let from_its_end = bent(&[[0.0, 21.0], [0.0, 28.0], [10.0, 28.0]]);
        let both = [&tops[..], &[Vec3::new(0.0, 25.0, 17.0)]].concat();
        let bodies = [&in_a_walls_place, &from_its_end, &b, &c, &d];
        // Chosen for every pick it is near, the first surface ends where only the second goes on.
        assert_eq!(closing_patch_parts(&bodies, &both), Some(vec![0, 2, 3, 4]));
        for (k, bodies) in each_first(&bodies).iter().enumerate() {
            let area = filled(&format!("body {k} first"), bodies, &both, &PatchSpec::default());
            assert!((area - 1232.0).abs() < 1e-9, "body {k} first: {area}");
        }
    }

    /// Two half tubes of radius 10 and a collar that stands on a quarter of one's rim. The three
    /// rims are drawn by different chords, so which is nearest the pick is down to the drawing, not
    /// the order. The patch is the disc of radius 10, 100π mm², in every order, and is on the two
    /// half tubes also where the nearest bodies close the loop.
    #[test]
    fn a_loop_of_arcs_closes_along_the_tube_and_not_the_collar_on_it() {
        let halves = [round(180.0, 180.0, [0.0, 20.0]), round(0.0, 180.0, [0.0, 20.0])];
        let rim = [Vec3::new(0.0, -10.0, 20.0), Vec3::new(0.0, 10.0, 20.0)];
        for start in [45.0, 60.0] {
            let collar = round(start, 90.0, [20.0, 26.0]);
            for bodies in each_first(&[&collar, &halves[0], &halves[1]]) {
                for at in [rim, [rim[1], rim[0]]] {
                    let area = filled("the rim", &bodies, &at, &PatchSpec::default());
                    assert!((area - 100.0 * std::f64::consts::PI).abs() < 1e-6, "collar from {start}: {area}");
                    let on = patched_bodies(&bodies, &at);
                    assert!(on.len() == 2 && on.iter().all(|k| !std::ptr::eq(bodies[*k], &collar)), "collar from {start}: {on:?}");
                }
            }
        }
    }

    /// A patch tangent to the walls is the one on the walls sewn together, whichever body comes
    /// first: it is tangent to the wall, not to the surface that stands on it.
    #[test]
    fn a_patch_along_a_wall_is_tangent_to_the_wall() {
        let ([a, b, c, d], tops) = box_walls();
        let flap = flap();
        let g1 = PatchSpec { continuity: Continuity::G1, ..PatchSpec::default() };
        let (lid, _) = patch_edges_report(&stitch(&[&a, &b, &c, &d], 0.0).unwrap(), &tops, &g1).unwrap();
        let want = measure(&lid).unwrap().area;
        assert!(want > 1300.0, "the patch leaves the walls upward: {want}");
        for bodies in each_first(&[&flap, &a, &b, &c, &d]) {
            let area = filled("tangent", &bodies, &tops, &g1);
            assert!((area - want).abs() < 1e-6 * want, "{area} for {want}");
        }
    }

    /// Loops apart from each other are a patch each (#15922) where a surface stands on a wall of
    /// one of them too: two squares of 10 × 10 = 100 mm².
    #[test]
    fn two_loops_are_filled_with_a_surface_standing_on_one_of_them() {
        let square = |x: f64| {
            let (c, z) = ([[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]], [0.0, 5.0]);
            [0, 1, 2, 3].map(|k| wall(c[k], c[(k + 1) % 4], z))
        };
        let middles = |x: f64| [[x + 5.0, 0.0], [x + 10.0, 5.0], [x + 5.0, 10.0], [x, 5.0]].map(|[x, y]| Vec3::new(x, y, 5.0));
        let (near, far, flap) = (square(0.0), square(30.0), wall([30.0, 3.0], [30.0, 7.0], [5.0, 9.0]));
        let bodies: Vec<&Body> = std::iter::once(&flap).chain(&near).chain(&far).collect();
        let at = [middles(0.0), middles(30.0)].concat();
        for bodies in each_first(&bodies) {
            let made = patches(&bodies, &at, &PatchSpec::default()).unwrap();
            let areas: Vec<f64> = made.iter().map(|(lid, _)| measure(lid).unwrap().area).collect();
            assert!(areas.len() == 2 && areas.iter().all(|a| (a - 100.0).abs() < 1e-9), "{areas:?}");
        }
    }

    /// Picks that close no loop on any of the bodies are refused as before. Where a surface stands on the
    /// whole of a wall's edge, the loop closes along either, and the nearest bodies are left.
    #[test]
    fn a_loop_open_on_every_body_is_refused_and_one_that_closes_is_left() {
        let ([a, b, c, d], tops) = box_walls();
        let flap = flap();
        let three = [tops[0], tops[1], tops[3]];
        assert_eq!(closing_patch_parts(&[&flap, &a, &b, &d], &three), None);
        let e = patches(&[&flap, &a, &b, &d], &three, &PatchSpec::default()).map(|made| made.len()).unwrap_err();
        assert!(e.to_string().contains("the edges do not form a closed loop"), "{e}");
        let whole = wall([0.0, 28.0], [0.0, 0.0], [17.0, 26.0]);
        for bodies in each_first(&[&whole, &a, &b, &c, &d]) {
            assert_eq!(closing_patch_parts(&bodies, &tops), None);
            assert!((filled("the whole edge", &bodies, &tops, &PatchSpec::default()) - 1232.0).abs() < 1e-9);
        }
    }
}
