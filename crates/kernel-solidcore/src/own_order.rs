//! A record put in the order of the topology its body was numbered by
//! ([`solidcraft_kernel_api::HeldBody::topology`]): a kernel may write its body in the neutral model
//! in any order, and the body's history, names and picks go by the topology's numbers. Which face
//! and edge of the record is which of the topology is given, by the ids that crossed with the body;
//! nothing is matched by its shape. Vertices need no ids: they are the ends of the edges.

use std::collections::HashMap;

use solidcore_record::brep::{Brep, Loop, OrientedFace, Region, Shell};
use solidcraft_kernel_api::topology::{TopoLoop, TopoShell, Topology, record_topology};

use crate::{KernelError, Result};

/// `record` numbered as `own` is, where `faces` are the record's faces and `edges` its edges, each
/// in `own`'s order. A loop may start at another edge in the record, and a face's surface may have
/// its normal the other way round: neither numbers anything.
///
/// # Errors
/// The record is not put together as `own` is: a shell, region or loop of one is none of the
/// other's, or an edge runs the other way. Nor can two loops of a single point on one face, or two
/// free points, be told apart.
pub(crate) fn in_own_order(mut record: Brep, own: &Topology, faces: &[u32], edges: &[u32]) -> Result<Brep> {
    let counts = [record.faces.len(), record.edges.len(), own.faces.len(), own.edges.len()];
    if counts != [faces.len(), edges.len(), faces.len(), edges.len()] {
        let [f, e, own_f, own_e] = counts;
        return Err(bad(format!("has {f} faces and {e} edges, and the original {own_f} and {own_e}")));
    }
    let ids = Ids { faces, edges };
    let shells = shells(&mut record, own, &ids)?;
    regions(&mut record, own, &shells)?;
    loops(&mut record, own, &ids)?;
    let part = record.canonical().map_err(|e| bad(format!("does not take the original's order: {e}")))?;
    if part.faces != faces || part.edges != edges || ends(&record_topology(&part.brep)) != ends(own) {
        let why = "an edge runs the other way or ends at another vertex, or a face's loops are listed otherwise";
        return Err(bad(format!("is not numbered as the original: {why}")));
    }
    Ok(part.brep)
}

fn bad(why: String) -> KernelError {
    KernelError::Invalid(format!("a body read from the neutral model {why}"))
}

/// The record's index of each face and edge of the topology.
struct Ids<'a> {
    faces: &'a [u32],
    edges: &'a [u32],
}

impl Ids<'_> {
    fn face(&self, f: u32) -> Result<u32> {
        self.faces.get(f as usize).copied().ok_or_else(|| bad(format!("has no face for the original's face {f}")))
    }

    fn edge(&self, e: u32) -> Result<u32> {
        self.edges.get(e as usize).copied().ok_or_else(|| bad(format!("has no edge for the original's edge {e}")))
    }

    fn edges(&self, list: &[u32]) -> Result<Vec<u32>> {
        list.iter().map(|&e| self.edge(e)).collect()
    }
}

fn sorted(ids: impl IntoIterator<Item = u32>) -> Vec<u32> {
    let mut ids: Vec<u32> = ids.into_iter().collect();
    ids.sort_unstable();
    ids
}

/// The record's shells put in `own`'s order, told by what they hold, and each one's faces and wire
/// edges in `own`'s. The new index of each.
fn shells(record: &mut Brep, own: &Topology, ids: &Ids<'_>) -> Result<HashMap<u32, u32>> {
    let mut held: HashMap<(u8, Vec<u32>), (u32, Shell)> = HashMap::new();
    for (i, shell) in (0..).zip(std::mem::take(&mut record.shells)) {
        let holds = match &shell {
            Shell::Faces { faces, .. } => (0, sorted(faces.iter().map(|f| f.face))),
            Shell::Wire { edges } => (1, sorted(edges.iter().copied())),
            // A free point has no id to tell it by, so there may be one.
            Shell::Vertex { .. } => (2, Vec::new()),
        };
        if held.insert(holds, (i, shell)).is_some() {
            return Err(bad("has two shells that cannot be told apart".into()));
        }
    }
    let mut now = HashMap::new();
    for (i, shell) in (0..).zip(&own.shell_members) {
        let holds = match shell {
            TopoShell::Faces { faces, .. } => (0, sorted(faces.iter().map(|f| ids.face(f.0)).collect::<Result<Vec<_>>>()?)),
            TopoShell::Wire { edges } => (1, sorted(ids.edges(edges)?)),
            TopoShell::Vertex { .. } => (2, Vec::new()),
        };
        let (was, found) = held.remove(&holds).ok_or_else(|| bad(format!("has no shell of what the original's shell {i} holds")))?;
        now.insert(was, i);
        record.shells.push(match (found, shell) {
            (Shell::Faces { faces: sides, wires: loose }, TopoShell::Faces { faces, wires }) => {
                let wires = ids.edges(wires)?;
                if sorted(loose) != sorted(wires.iter().copied()) {
                    return Err(bad(format!("has other wire edges in the original's shell {i}")));
                }
                let forward: HashMap<u32, bool> = sides.iter().map(|s| (s.face, s.forward)).collect();
                let faces = faces.iter().map(|&(f, _)| {
                    let face = ids.face(f)?;
                    let forward = forward.get(&face).copied().ok_or_else(|| bad(format!("has the original's face {f} in another shell")))?;
                    Ok(OrientedFace { face, forward })
                });
                Shell::Faces { faces: faces.collect::<Result<_>>()?, wires }
            }
            (_, TopoShell::Wire { edges }) => Shell::Wire { edges: ids.edges(edges)? },
            (found, _) => found,
        });
    }
    if held.is_empty() { Ok(now) } else { Err(bad("has a shell that the original does not".into())) }
}

/// The record's regions put in `own`'s order, told by their shells: the outer one, then the others
/// in any order.
fn regions(record: &mut Brep, own: &Topology, now: &HashMap<u32, u32>) -> Result<()> {
    for s in record.regions.iter_mut().flat_map(|r| &mut r.shells) {
        *s = now.get(s).copied().ok_or_else(|| bad(format!("has no shell {s}")))?;
    }
    let told = |regions: &[Region]| {
        let infinite = regions.first().map(|r| (r.void, sorted(r.shells.iter().copied())));
        let bounded = regions.iter().skip(1);
        let mut bounded: Vec<_> = bounded.map(|r| (r.void, r.shells.first().copied(), sorted(r.shells.iter().copied()))).collect();
        bounded.sort_unstable();
        (infinite, bounded)
    };
    let regions: Vec<Region> = own.regions.iter().map(|r| Region { shells: r.shells.clone(), void: r.void }).collect();
    if told(&record.regions) != told(&regions) {
        return Err(bad("has its shells about other regions than the original".into()));
    }
    record.regions = regions;
    Ok(())
}

/// The record's loops put in `own`'s order, each started where `own`'s starts, and the uses of the
/// edges renamed with them, so an edge of more than two faces keeps their order round it.
fn loops(record: &mut Brep, own: &Topology, ids: &Ids<'_>) -> Result<()> {
    let (own_side, side) = (sides(own), sides(&record_topology(record)));
    let mut moved = HashMap::new();
    for (f, loops) in (0..).zip(&own.faces) {
        let at = ids.face(f)?;
        let face = record.faces.get_mut(at as usize).ok_or_else(|| bad(format!("has no face {at}")))?;
        let (own_along, along) = (own_side.get(&f) != Some(&false), side.get(&at) != Some(&false));
        let mut was: Vec<Option<Loop>> = std::mem::take(&mut face.loops).into_iter().map(Some).collect();
        let walks: Vec<Option<Vec<(u32, bool)>>> = was
            .iter()
            .map(|l| match l {
                Some(Loop::Edges { edges }) => Some(walked(edges.iter().map(|u| (u.edge, u.forward)), along)),
                _ => None,
            })
            .collect();
        if loops.iter().filter(|l| matches!(l, TopoLoop::Vertex(_))).count() > 1 {
            return Err(bad(format!("has two loops of a single point on the original's face {f}, which cannot be told apart")));
        }
        for (now, l) in (0..).zip(listed(loops)) {
            let found = match l {
                TopoLoop::Vertex(_) => walks.iter().position(Option::is_none).map(|k| (k, 0)),
                TopoLoop::Edges(uses) => {
                    let uses = uses.iter().map(|&(e, forward)| Ok((ids.edge(e)?, forward))).collect::<Result<Vec<_>>>()?;
                    let want = walked(uses.into_iter(), own_along);
                    walks.iter().enumerate().find_map(|(k, walk)| Some((k, start(walk.as_ref()?, &want)?)))
                }
            };
            let taken = found.and_then(|(k, from)| Some((k, from, was.get_mut(k)?.take()?)));
            let (k, from, mut l) = taken.ok_or_else(|| bad(format!("has no loop of the edges of loop {now} of the original's face {f}")))?;
            if let Loop::Edges { edges } = &mut l {
                let n = edges.len();
                // Where the walk starts, in the order the loop is stored in.
                let shift = if along { from } else { (n - from) % n };
                edges.rotate_left(shift);
                moved.extend((0..n).map(|new| ((at, k, (new + shift) % n), (now, new))));
            }
            face.loops.push(l);
        }
        if was.iter().any(Option::is_some) {
            return Err(bad(format!("has more loops than the original on its face {f}")));
        }
    }
    for u in record.edges.iter_mut().flat_map(|e| &mut e.uses) {
        let now = moved.get(&(u.face, u.r#loop as usize, u.position as usize));
        let now = now.and_then(|&(l, position)| Some((l, u32::try_from(position).ok()?)));
        (u.r#loop, u.position) = now.ok_or_else(|| bad("uses an edge where no loop has it".into()))?;
    }
    Ok(())
}

/// A face's loops in the order its record lists them: as they are, but for a loop of a single point
/// that comes first, which goes behind the loops of edges. A record's first loop is one of edges.
fn listed(loops: &[TopoLoop]) -> Vec<&TopoLoop> {
    let mut listed: Vec<&TopoLoop> = loops.iter().collect();
    if matches!(loops.first(), Some(TopoLoop::Vertex(_))) {
        listed.sort_by_key(|l| matches!(l, TopoLoop::Vertex(_)));
    }
    listed
}

/// Whether the canonical walk goes round each face forwards: as the first shell to list it uses it.
fn sides(t: &Topology) -> HashMap<u32, bool> {
    let mut first = HashMap::new();
    for shell in &t.shell_members {
        if let TopoShell::Faces { faces, .. } = shell {
            for &(f, forward) in faces {
                first.entry(f).or_insert(forward);
            }
        }
    }
    first
}

/// A loop's uses as the canonical walk meets them, each with whether it goes along its edge. The
/// same round for a face held with its normal the other way, whose loops are stored backwards.
fn walked(uses: impl DoubleEndedIterator<Item = (u32, bool)>, along: bool) -> Vec<(u32, bool)> {
    if along { uses.collect() } else { uses.rev().map(|(e, forward)| (e, !forward)).collect() }
}

/// Where in the round `walk` the round `want` starts; `None` where they are not one round.
fn start(walk: &[(u32, bool)], want: &[(u32, bool)]) -> Option<usize> {
    let round = |from: usize| walk.iter().skip(from).chain(walk.iter().take(from)).eq(want);
    (0..walk.len()).find(|&from| walk.get(from) == want.first() && round(from))
}

/// What a topology numbers beside its faces and edges: how many vertices, the ends of each edge, each
/// face's loops in the order of its record as the canonical walk meets them, and the free points.
fn ends(t: &Topology) -> (usize, Vec<[u32; 2]>, Vec<Vec<TopoLoop>>, Vec<u32>) {
    let side = sides(t);
    let faces = (0..).zip(&t.faces).map(|(f, loops)| {
        let along = side.get(&f) != Some(&false);
        let walk = |l: &TopoLoop| match l {
            TopoLoop::Edges(uses) => TopoLoop::Edges(walked(uses.iter().copied(), along)),
            TopoLoop::Vertex(v) => TopoLoop::Vertex(*v),
        };
        listed(loops).into_iter().map(walk).collect()
    });
    let free = t.shell_members.iter().filter_map(|s| if let TopoShell::Vertex { vertex } = s { Some(*vertex) } else { None });
    (t.vertices, t.edges.iter().map(|e| e.vertices).collect(), faces.collect(), free.collect())
}

#[cfg(test)]
mod tests {
    use solidcore_record::brep::Vertex;
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

    use super::*;
    use crate::{Body, BoolOp, boolean, box_solid, cylinder};

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn cut(from: &Body, tool: &Body) -> Body {
        boolean(from, tool, BoolOp::Cut).unwrap().unwrap()
    }

    /// A block with a hole, one with a void and a solid beside it, a ball, and a cone to its tip.
    fn bodies() -> Vec<(&'static str, Brep)> {
        let block = box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 4.0)).unwrap();
        let hole = cylinder(v(5.0, 5.0, -1.0), v(0.0, 0.0, 1.0), 2.0, 6.0).unwrap();
        let hollow = cut(&block, &box_solid(v(3.0, 3.0, 1.0), v(7.0, 7.0, 3.0)).unwrap());
        let far = box_solid(v(20.0, 0.0, 0.0), v(21.0, 2.0, 3.0)).unwrap();
        let tri = Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 3.0)]), holes: Vec::new() };
        let turn = 2.0 * std::f64::consts::PI;
        let cone = crate::revolve(&Plane::XY, &[tri], Vec2::ZERO, Vec2::Y, turn).unwrap().pop().unwrap();
        vec![
            ("a drilled block", cut(&block, &hole).record().clone()),
            ("a void and two solids", crate::ops::join_apart(&[hollow, far]).unwrap().unwrap().record().clone()),
            ("a ball", crate::sphere(v(0.0, 0.0, 0.0), 3.0).unwrap().record().clone()),
            ("a cone", cone.record().clone()),
        ]
    }

    /// `record` as another kernel might list it, and the index there of each of its faces and edges:
    /// its shells and solids the other way round, its shells' faces and its faces' loops too, and
    /// each loop from its second edge.
    fn relisted(record: &Brep) -> (Brep, Vec<u32>, Vec<u32>) {
        let mut b = record.clone();
        b.regions[1..].reverse();
        b.regions[0].shells.reverse();
        for shell in &mut b.shells {
            if let Shell::Faces { faces, .. } = shell {
                faces.reverse();
            }
        }
        for face in &mut b.faces {
            face.loops.reverse();
            for l in &mut face.loops {
                if let Loop::Edges { edges } = l {
                    edges.rotate_left(1);
                }
            }
        }
        let part = b.canonical().unwrap();
        let at = |old: &[u32]| (0..old.len() as u32).map(|i| old.iter().position(|o| *o == i).unwrap() as u32).collect();
        (part.brep, at(&part.faces), at(&part.edges))
    }

    #[test]
    fn a_record_in_another_order_is_put_back_whole() {
        for (what, record) in bodies() {
            let (other, faces, edges) = relisted(&record);
            assert_ne!(other, record, "{what}: listed otherwise");
            assert_eq!(in_own_order(other, &record_topology(&record), &faces, &edges).unwrap(), record, "{what}");
        }
    }

    #[test]
    fn a_face_held_with_its_normal_the_other_way_keeps_its_numbers() {
        for (what, record) in bodies() {
            let (mut other, faces, edges) = relisted(&record);
            let turned = other.faces.len() as u32 - 1;
            for shell in &mut other.shells {
                if let Shell::Faces { faces, .. } = shell {
                    faces.iter_mut().filter(|s| s.face == turned).for_each(|s| s.forward = !s.forward);
                }
            }
            for l in &mut other.faces[turned as usize].loops {
                if let Loop::Edges { edges } = l {
                    edges.reverse();
                    edges.iter_mut().for_each(|u| u.forward = !u.forward);
                }
            }
            let n = other.faces.len() as u32;
            let part = other.canonical().unwrap();
            assert_eq!((part.faces, part.edges), ((0..n).collect(), (0..part.brep.edges.len() as u32).collect()), "{what}: walked as before");
            let own = record_topology(&record);
            let got = in_own_order(part.brep, &own, &faces, &edges).unwrap();
            assert_eq!(ends(&record_topology(&got)), ends(&own), "{what}");
            let on = |b: &Brep| b.faces.iter().map(|f| f.surface.clone()).collect::<Vec<_>>();
            let along = |b: &Brep| b.edges.iter().map(|e| e.curve.clone()).collect::<Vec<_>>();
            assert_eq!((on(&got), along(&got)), (on(&record), along(&record)), "{what}");
        }
    }

    /// A block's face with two holes and a point on it, whose loops are listed edges, point, edges,
    /// edges: a use is asked for by the number of its loop, so the point keeps its place. Only a
    /// topology that starts with the point has it last, as a record starts with a loop of edges.
    #[test]
    fn a_point_among_a_face_s_loops_keeps_its_place() {
        let hole = |x: f64| cylinder(v(x, 5.0, -1.0), v(0.0, 0.0, 1.0), 1.0, 6.0).unwrap();
        let block = box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 4.0)).unwrap();
        let mut plain = cut(&cut(&block, &hole(3.0)), &hole(7.0)).record().clone();
        let face = plain.faces.iter().position(|f| f.loops.len() == 3).unwrap();
        let Loop::Edges { edges: outer } = &plain.faces[face].loops[0] else { panic!("a loop of edges") };
        let corner = plain.edges[outer[0].edge as usize].vertices[0];
        let height = plain.vertices[corner as usize].point[2];
        let vertex = plain.vertices.len() as u32;
        plain.vertices.push(Vertex { point: [5.0, 1.0, height], tolerance: plain.tolerance });
        let with_the_point_at = |place: usize| {
            let mut record = plain.clone();
            record.faces[face].loops.insert(place, Loop::Vertex { vertex });
            record.canonical().unwrap().brep
        };
        let (record, last) = (with_the_point_at(1), with_the_point_at(3));
        let own = record_topology(&record);
        assert!(matches!(own.faces[face][..], [TopoLoop::Edges(_), TopoLoop::Vertex(_), TopoLoop::Edges(_), TopoLoop::Edges(_)]));
        let (other, faces, edges) = relisted(&record);
        assert_eq!(in_own_order(other.clone(), &own, &faces, &edges).unwrap(), record);
        assert_ne!(ends(&record_topology(&last)), ends(&own), "the last check tells the two orders apart");
        let mut first = own;
        first.faces[face].swap(0, 1);
        assert_eq!(in_own_order(other, &first, &faces, &edges).unwrap(), last);
    }

    #[test]
    fn a_free_point_comes_back_and_two_are_refused() {
        let mut record = bodies().remove(0).1;
        let mut free = |x: f64| {
            let (vertex, shell) = (record.vertices.len() as u32, record.shells.len() as u32);
            record.vertices.push(Vertex { point: [x, 0.0, 9.0], tolerance: record.tolerance });
            record.shells.push(Shell::Vertex { vertex });
            record.regions[0].shells.push(shell);
            record.clone()
        };
        let (one, two) = (free(1.0), free(2.0));
        let (other, faces, edges) = relisted(&one);
        assert_eq!(in_own_order(other, &record_topology(&one), &faces, &edges).unwrap(), one);
        let (other, faces, edges) = relisted(&two);
        let e = in_own_order(other, &record_topology(&two), &faces, &edges).unwrap_err().to_string();
        assert!(e.contains("two shells that cannot be told apart"), "{e}");
    }

    #[test]
    fn a_record_put_together_otherwise_is_refused() {
        let record = bodies().remove(0).1;
        let own = record_topology(&record);
        let (other, faces, edges) = relisted(&record);
        let refused = |own: &Topology, faces: &[u32], edges: &[u32], says: &str| {
            let e = in_own_order(other.clone(), own, faces, edges).unwrap_err().to_string();
            assert!(e.contains(says), "{e}");
        };
        let mut crossed = faces.clone();
        crossed.swap(0, 1);
        refused(&own, &crossed, &edges, "has no loop of the edges of loop 0");
        let block = box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 4.0)).unwrap();
        refused(&record_topology(block.record()), &faces[1..], &edges[3..], "has 7 faces and 15 edges, and the original 6 and 12");
        let mut round = own.clone();
        round.edges[0].vertices.reverse();
        refused(&round, &faces, &edges, "an edge runs the other way");
        let mut inside = own.clone();
        inside.regions[1].void = true;
        refused(&inside, &faces, &edges, "about other regions");
    }
}
