//! Spin edge: an edge between two four-sided faces turns to the next pair of their six corners.
use super::symmetry::Symmetry;
use super::{Cage, Result, SubdivisionError, Topology, bad, key};
use std::collections::{BTreeMap, BTreeSet};

/// An edge after its turn: its new ends, and the two faces beside it under their old numbers.
#[derive(Clone, Copy, PartialEq)]
struct Turned {
    ends: [usize; 2],
    faces: [(usize, [usize; 4]); 2],
}

impl Cage {
    /// Turn each of `edges` to the next pair of corners of the two faces beside it, anticlockwise as
    /// seen from the side the faces look to, and the copies `symmetry` gives them along with them: a
    /// mirror image turns clockwise. Three turns bring an edge and its two faces back. No point moves,
    /// and points keep their numbers; an edge takes its crease along. Also returns where `edges` went,
    /// in their order.
    ///
    /// # Errors
    /// An edge without a four-sided face on both sides; two edges at one face; an edge that is its own
    /// mirror image; an inner point that would keep two edges; faces that would not make a valid cage.
    pub fn spin_edges(&self, edges: &[[usize; 2]], symmetry: Option<&Symmetry>) -> Result<(Self, Vec<[usize; 2]>)> {
        if edges.is_empty() {
            return Err(bad("select one or more edges between two faces"));
        }
        let topology = self.topology()?;
        let mut turned = BTreeMap::new();
        // Of an edge and its mirror image the one beside the lowest face leads. A turn does not change
        // which one that is, so the next turn goes on the same way.
        let mut leading = edges.to_vec();
        leading.sort_by_key(|&[a, b]| topology.lookup.get(&key(a, b)).map(|&edge| topology.edges[edge].faces[0]));
        for [a, b] in leading {
            if !turned.contains_key(&key(a, b)) {
                self.turn_with_copies([a, b], symmetry, &topology, &mut turned)?;
            }
        }
        let mut out = self.clone();
        let mut changed = BTreeSet::new();
        for (id, face) in turned.values().flat_map(|to| &to.faces) {
            if !changed.insert(id) {
                return Err(bad("two of the edges to turn, copies included, lie on one face; turn them one after the other, or turn \
                                symmetry off if one is a copy"));
            }
            out.faces[*id] = face.to_vec();
        }
        for crease in &mut out.edge_creases {
            if let Some(to) = turned.get(&key(crease.edge[0], crease.edge[1])) {
                crease.edge = to.ends;
            }
        }
        let after = out.topology()?;
        for &point in turned.keys().flat_map(|(a, b)| [a, b]) {
            // A corner of the open border may have two edges.
            if after.incident[point].len() == 2 && after.incident[point].iter().all(|&edge| after.edges[edge].faces.len() == 2) {
                return Err(SubdivisionError(format!("point {point} would keep only two edges, and it needs three")));
            }
        }
        Ok((out, edges.iter().filter_map(|&[a, b]| turned.get(&key(a, b))).map(|to| to.ends).collect()))
    }

    /// Adds the turn of `edge` and of its copies to `turned`.
    fn turn_with_copies(
        &self,
        edge: [usize; 2],
        symmetry: Option<&Symmetry>,
        topology: &Topology,
        turned: &mut BTreeMap<(usize, usize), Turned>,
    ) -> Result<()> {
        let mut at = edge;
        for step in 0..symmetry.map_or(1, Symmetry::order) {
            let mirrored = step == 1 && symmetry.is_some_and(|symmetry| symmetry.circular.is_none());
            let to = self.turn(at, mirrored, topology)?;
            if turned.insert(key(at[0], at[1]), to).is_some_and(|before| before != to) {
                return Err(SubdivisionError(format!(
                    "edge {}-{} is its own mirror image, which would turn the other way; turn symmetry off to turn it",
                    edge[0], edge[1]
                )));
            }
            if let Some(symmetry) = symmetry {
                at = [symmetry.image(at[0])?, symmetry.image(at[1])?];
            }
        }
        Ok(())
    }

    /// The turn of one edge, anticlockwise or `clockwise`.
    fn turn(&self, [a, b]: [usize; 2], clockwise: bool, topology: &Topology) -> Result<Turned> {
        let edge = topology.lookup.get(&key(a, b)).map(|&id| &topology.edges[id]).ok_or_else(|| bad("select existing edges of the cage"))?;
        let refused = |why: String| Err(SubdivisionError(format!("edge {a}-{b} cannot turn: {why}")));
        let &[first, second] = &edge.faces[..] else { return refused("it lies on the open border, with a face on one side only".into()) };
        // Each face starts with the edge; the two faces run along it in opposite directions.
        let (Some([p, q, r, s]), Some([_, _, t, u])) = (from_edge(&self.faces[first], [a, b]), from_edge(&self.faces[second], [a, b])) else {
            let sides = [first, second].map(|id| self.faces[id].len());
            return refused(format!("the faces beside it have {} and {} sides, and both need four", sides[0], sides[1]));
        };
        // The six corners in the order of the first face; the edge goes from the first to the fourth.
        let ring = [q, r, s, p, t, u];
        let start = if clockwise { 5 } else { 1 };
        let (low, high) = key(ring[start], ring[(start + 3) % 6]);
        // The faces change places when the edge leaves the lowest of the six points. That is once in three
        // turns, so the third brings each face back under its own number.
        let from = if ring.iter().min() == [a, b].iter().min() { start + 3 } else { start };
        let face = |from: usize| [0, 1, 2, 3].map(|i| ring[(from + i) % 6]);
        Ok(Turned { ends: [low, high], faces: [(first, face(from)), (second, face(from + 3))] })
    }
}

/// The corners of a four-sided `face`, from the end of `edge` where the face starts to run along it.
fn from_edge(face: &[usize], edge: [usize; 2]) -> Option<[usize; 4]> {
    let &[a, b, c, d] = face else { return None };
    [[a, b, c, d], [b, c, d, a], [c, d, a, b], [d, a, b, c]].into_iter().find(|turned| edge.contains(&turned[0]) && edge.contains(&turned[1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symmetry::canonical_cycle;
    use crate::{EdgeCrease, VertexCrease, primitives::Parameters};
    use cad_geom::symmetry::{CircularAxis, SymmetryMap};
    use cad_values::Vec3;
    use solidcraft_geom::prelude::*;

    /// A flat sheet of `nx` by `ny` faces of 10 mm about the origin, looking up.
    fn sheet(nx: usize, ny: usize) -> Cage {
        Parameters { kind: "face".into(), segments: [nx, ny, 1], dimensions: [10.0 * nx as f64, 10.0 * ny as f64, 1.0], ..Default::default() }
            .build()
            .unwrap()
    }
    fn at(cage: &Cage, [x, y, z]: [f64; 3]) -> usize {
        cage.points.iter().position(|point| point.dist(Vec3::new(x, y, z)) < 1e-9).unwrap_or_else(|| panic!("no point at {x}, {y}, {z}"))
    }
    /// The edge between two places on a sheet.
    fn edge(cage: &Cage, from: [f64; 2], to: [f64; 2]) -> [usize; 2] {
        [from, to].map(|[x, y]| at(cage, [x, y, 0.0]))
    }
    /// Where the ends of an edge lie on a sheet, in order.
    fn place(cage: &Cage, edge: [usize; 2]) -> [[i64; 2]; 2] {
        let mut ends = edge.map(|id| [cage.points[id].x.round() as i64, cage.points[id].y.round() as i64]);
        ends.sort_unstable();
        ends
    }
    /// The cage after a turn: no point has moved, all faces have four sides, and `changed` of them are
    /// new. On a sheet they still look up and cover it once.
    fn spun(cage: &Cage, edges: &[[usize; 2]], symmetry: Option<&Symmetry>, changed: usize) -> (Cage, Vec<[usize; 2]>) {
        let (out, ends) = cage.spin_edges(edges, symmetry).unwrap();
        assert_eq!((&out.points, out.faces.len(), ends.len()), (&cage.points, cage.faces.len(), edges.len()));
        assert_eq!(out.faces.iter().zip(&cage.faces).filter(|(new, old)| new != old).count(), changed);
        assert!(out.faces.iter().all(|face| face.len() == 4));
        if cage.points.iter().all(|point| point.z == 0.0) {
            let areas = |cage: &Cage| {
                let twice = |face: &Vec<usize>| (0..4).map(|i| cage.points[face[i]].cross(cage.points[face[(i + 1) % 4]]).z).sum::<f64>();
                cage.faces.iter().map(twice).collect::<Vec<_>>()
            };
            assert!(areas(&out).iter().all(|&area| area > 0.0));
            assert!((areas(&out).iter().sum::<f64>() - areas(cage).iter().sum::<f64>()).abs() < 1e-9);
        }
        (out, ends)
    }
    /// The faces by number, each from its lowest corner on.
    fn faces(cage: &Cage) -> Vec<Vec<usize>> {
        cage.faces.iter().map(|face| canonical_cycle(face.clone()).unwrap()).collect()
    }
    fn refusal(cage: &Cage, edges: &[[usize; 2]], symmetry: Option<&Symmetry>) -> String {
        cage.spin_edges(edges, symmetry).unwrap_err().to_string()
    }

    #[test]
    fn an_edge_goes_to_the_next_corners_and_is_back_after_three_turns() {
        // The edge between the upper and the lower face in the middle of three columns.
        let sheet = sheet(3, 2);
        let start = edge(&sheet, [-5.0, 0.0], [5.0, 0.0]);
        let (one, first) = spun(&sheet, &[start], None, 2);
        assert_eq!(place(&one, first[0]), [[-5, -10], [5, 10]]);
        let (two, second) = spun(&one, &first, None, 2);
        assert_eq!(place(&two, second[0]), [[-5, 10], [5, -10]]);
        let (three, third) = spun(&two, &second, None, 2);
        assert_eq!(place(&three, third[0]), [[-5, 0], [5, 0]]);
        // Each face is back under its own number too.
        assert_eq!(faces(&three), faces(&sheet));
    }

    #[test]
    fn a_crease_goes_with_its_edge_and_the_others_stay() {
        let mut sheet = sheet(3, 2);
        let [turned, other] = [edge(&sheet, [-5.0, 0.0], [5.0, 0.0]), edge(&sheet, [5.0, 0.0], [5.0, 10.0])];
        let vertex = VertexCrease { vertex: turned[0], sharpness: 1.0 };
        sheet.edge_creases = vec![EdgeCrease { edge: turned, sharpness: 3.0 }, EdgeCrease { edge: other, sharpness: 2.0 }];
        sheet.vertex_creases = vec![vertex.clone()];
        let (out, ends) = spun(&sheet, &[turned], None, 2);
        assert_eq!(out.edge_creases, [EdgeCrease { edge: ends[0], sharpness: 3.0 }, EdgeCrease { edge: other, sharpness: 2.0 }]);
        assert_eq!(out.vertex_creases, [vertex]);
    }

    #[test]
    fn a_mirror_image_turns_the_other_way() {
        let sheet = sheet(4, 2);
        let mirror = Symmetry::new(&sheet, 0).unwrap();
        let [right, left] = [1.0, -1.0].map(|side| edge(&sheet, [side * 10.0, 0.0], [side * 20.0, 0.0]));
        let (one, ends) = spun(&sheet, &[right], Some(&mirror), 4);
        assert_eq!(place(&one, ends[0]), [[10, -10], [20, 10]]);
        // Of both picked the left one leads, which has the lowest face, and each pick is told where it went.
        let (both, ends) = spun(&sheet, &[right, left], Some(&mirror), 4);
        assert_eq!(both, spun(&sheet, &[left], Some(&mirror), 4).0);
        assert_eq!([ends[0], ends[1]].map(|ends| place(&both, ends)), [[[10, 10], [20, -10]], [[-20, -10], [-10, 10]]]);
        // On a box a turn can change which of the two has the lower points. They still go on the same way,
        // also when they are given in the order of their points, as the window does.
        let boxed = Parameters { dimensions: [40.0; 3], segments: [2; 3], ..Default::default() }.build().unwrap();
        let across = Symmetry::new(&boxed, 0).unwrap();
        let mut picks = [20.0, -20.0].map(|x| [[x, 0.0, -20.0], [x, 0.0, 0.0]].map(|place| at(&boxed, place))).to_vec();
        let mut cage = boxed.clone();
        let mut seen = Vec::new();
        for _ in 0..3 {
            picks.sort_unstable();
            (cage, picks) = spun(&cage, &picks, Some(&across), 4);
            seen.push(faces(&cage));
        }
        assert_eq!(seen[2], faces(&boxed));
        assert_ne!(seen[1], seen[2]);
        // On the plane and across it an edge is its own image.
        assert!(refusal(&sheet, &[edge(&sheet, [0.0, 0.0], [0.0, 10.0])], Some(&mirror)).contains("its own mirror image"));
        let odd = self::sheet(3, 2);
        let mirror = Symmetry::new(&odd, 0).unwrap();
        assert!(refusal(&odd, &[edge(&odd, [-5.0, 0.0], [5.0, 0.0])], Some(&mirror)).contains("its own mirror image"));
    }

    #[test]
    fn copies_around_an_axis_turn_the_same_way() {
        let around = |cage: &Cage, sectors| {
            Symmetry::of(SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, sectors).unwrap()), Vec::new()).rederive(cage).unwrap()
        };
        // An edge through the axis of two sectors is its own copy, and one off it has another.
        let sheet = sheet(3, 2);
        let half = around(&sheet, 2);
        let (one, ends) = spun(&sheet, &[edge(&sheet, [-5.0, 0.0], [5.0, 0.0])], Some(&half), 2);
        assert_eq!(place(&one, ends[0]), [[-5, -10], [5, 10]]);
        let (two, ends) = spun(&sheet, &[edge(&sheet, [5.0, 0.0], [15.0, 0.0])], Some(&half), 4);
        assert_eq!(place(&two, ends[0]), [[5, -10], [15, 10]]);
        let square = self::sheet(4, 4);
        let quarter = around(&square, 4);
        let (four, ends) = spun(&square, &[edge(&square, [10.0, 0.0], [20.0, 0.0])], Some(&quarter), 8);
        assert_eq!(place(&four, ends[0]), [[10, -10], [20, 10]]);
        // Four copies that meet at the axis lie on each other's faces.
        assert!(refusal(&square, &[edge(&square, [0.0, 0.0], [10.0, 0.0])], Some(&quarter)).contains("lie on one face"));
    }

    #[test]
    fn edges_that_cannot_turn_are_refused_in_words() {
        let sheet = sheet(3, 2);
        assert!(refusal(&sheet, &[], None).contains("select one or more edges"));
        assert!(refusal(&sheet, &[[0, 999]], None).contains("select existing edges"));
        assert!(refusal(&sheet, &[edge(&sheet, [-5.0, -10.0], [5.0, -10.0])], None).contains("open border"));
        let across = [edge(&sheet, [-5.0, 0.0], [-5.0, 10.0]), edge(&sheet, [5.0, 0.0], [5.0, 10.0])];
        assert!(refusal(&sheet, &across, None).contains("lie on one face"));
        // A face with three sides beside it.
        let mut corner = self::sheet(2, 1);
        let [a, b, c, d] = corner.faces[1][..] else { panic!("four sides") };
        corner.faces[1] = vec![a, b, c];
        corner.faces.push(vec![a, c, d]);
        assert!(refusal(&corner, &[edge(&corner, [0.0, -5.0], [0.0, 5.0])], None).contains("and both need four"));
        // A corner of a box has three edges, and the middle of its side has four.
        let boxed = Parameters { dimensions: [40.0; 3], segments: [2, 1, 1], ..Default::default() }.build().unwrap();
        let [corner, middle, back] = [[20.0, -20.0, 20.0], [0.0, -20.0, 20.0], [0.0, 20.0, 20.0]].map(|place| at(&boxed, place));
        assert!(refusal(&boxed, &[[middle, corner]], None).contains("would keep only two edges"));
        spun(&boxed, &[[middle, back]], None, 2);
    }
}
