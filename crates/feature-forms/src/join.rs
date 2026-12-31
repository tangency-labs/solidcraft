//! Join triangles: pairs of neighbouring triangles become four-sided faces.
use super::symmetry::Symmetry;
use super::{Cage, Edge, Result, SubdivisionError, bad, key};
use solidcraft_kernel::form_services::form_cage::pair_shapes;
use std::collections::{BTreeMap, BTreeSet};

/// The largest angle between two joined triangles where none is asked for, in degrees.
pub const FOLD: f64 = 40.0;
/// The farthest a corner of a joined face may be from a right angle, in degrees: 20° to 160°.
const SKEW: f64 = 70.0;
/// Shapes nearer to each other than this, in radians, count as the same: 0.06°, which is above the
/// rounding of a mesh file's coordinates.
const SAME: f64 = 1e-3;

/// A cage after Join Triangles.
#[derive(Clone, Debug)]
pub struct Joined {
    /// The cage, with every point as it was.
    pub cage: Cage,
    /// The four-sided faces made.
    pub faces: usize,
    /// The triangles that stay, of those that were to be joined.
    pub left: usize,
}

/// Two triangles that share an edge.
struct Pair {
    /// Their numbers, the lower first.
    faces: [usize; 2],
    /// Their corners around both, from an end of the shared edge.
    corners: [usize; 4],
}

impl Cage {
    /// Join neighbouring triangles two by two into four-sided faces: those of `faces`, or all without
    /// any. The flattest pair that comes nearest to a rectangle goes first. `fold` is the largest angle
    /// between two triangles that are joined, in degrees. No point moves, and points keep their numbers.
    /// The copies that `symmetry` gives a pair are joined along with it.
    ///
    /// Triangles stay apart across a crease, where the face would have a corner below 20° or above
    /// 160°, and where a point inside the cage would keep two edges.
    ///
    /// # Errors
    /// An angle outside 0 to 90; faces that do not exist; no triangle among them, or no pair to join.
    pub fn join_triangles(&self, faces: &[usize], fold: f64, symmetry: Option<&Symmetry>) -> Result<Joined> {
        if !(0.0..=90.0).contains(&fold) {
            return Err(bad("the angle must be between 0 and 90 degrees"));
        }
        let mut chosen = if faces.is_empty() { (0..self.faces.len()).collect() } else { self.selected_faces(faces)? };
        if let Some(symmetry) = symmetry.filter(|_| !faces.is_empty()) {
            chosen.extend(symmetry.mirror_face_selection(&self.faces, faces)?);
        }
        chosen.retain(|&id| self.faces[id].len() == 3);
        if chosen.is_empty() {
            return Err(bad("there are no triangles to join"));
        }
        let topology = self.topology()?;
        let creased: BTreeSet<_> = self.edge_creases.iter().map(|crease| key(crease.edge[0], crease.edge[1])).collect();
        let pairs: BTreeMap<_, _> = topology
            .edges
            .iter()
            .filter(|edge| !creased.contains(&(edge.a, edge.b)) && edge.faces.iter().all(|id| chosen.contains(id)))
            .filter_map(|edge| Some(((edge.a, edge.b), self.pair(edge)?)))
            .collect();

        // A pair and its copies are joined together or not at all. The pair at their lowest edge stands
        // for them all, so that rounding cannot tell a pair from its copy.
        let mut groups = Vec::new();
        for (&edge, pair) in &pairs {
            let copies = copies(edge, symmetry)?;
            if copies.first() == Some(&edge) {
                groups.push((pair.corners, copies));
            }
        }
        let shapes = pair_shapes(&self.points, &groups.iter().map(|(corners, _)| *corners).collect::<Vec<_>>()).map_err(|e| bad(&e.to_string()))?;
        let mut order: Vec<_> = groups
            .iter()
            .zip(shapes)
            .filter_map(|((_, copies), shape)| {
                let shape = shape.filter(|shape| shape.fold <= fold.to_radians() + SAME && shape.skew <= SKEW.to_radians() + SAME)?;
                Some((((shape.fold + shape.skew) / SAME).round() as u64, copies))
            })
            .collect();
        order.sort();

        // How many edges a point can lose: one inside the cage keeps three.
        let spare = |point: usize| {
            let around = &topology.incident[point];
            if around.iter().any(|&edge| topology.edges[edge].faces.len() == 1) { around.len() } else { around.len().saturating_sub(3) }
        };
        let mut lost = vec![0; self.points.len()];
        let mut taken = BTreeSet::new();
        let mut made = BTreeMap::new();
        for (_, copies) in order {
            let Some(group) = copies.iter().map(|edge| pairs.get(edge)).collect::<Option<Vec<_>>>() else { continue };
            let triangles: BTreeSet<_> = group.iter().flat_map(|pair| pair.faces).collect();
            if triangles.len() != 2 * group.len() || !triangles.is_disjoint(&taken) {
                continue;
            }
            let ends = || copies.iter().flat_map(|&(a, b)| [a, b]);
            ends().for_each(|point| lost[point] += 1);
            if ends().any(|point| lost[point] > spare(point)) {
                ends().for_each(|point| lost[point] -= 1);
                continue;
            }
            taken.extend(triangles);
            made.extend(group.iter().map(|pair| (pair.faces[0], pair.corners)));
        }
        if made.is_empty() {
            return Err(SubdivisionError(format!(
                "no two of these triangles fit together as one face: they do not share a free edge, meet at more than {fold}°, or would \
                 make a corner below 20° or above 160°"
            )));
        }

        // The new face takes the place of the first triangle of its pair.
        let faces = self.faces.iter().enumerate().filter_map(|(id, face)| match made.get(&id) {
            Some(corners) => Some(corners.to_vec()),
            None => (!taken.contains(&id)).then(|| face.clone()),
        });
        let cage = Self { faces: faces.collect(), ..self.clone() };
        cage.validate()?;
        Ok(Joined { cage, faces: made.len(), left: chosen.len() - taken.len() })
    }

    /// The two triangles beside `edge`; none where only one face lies there.
    fn pair(&self, edge: &Edge) -> Option<Pair> {
        let &[first, second] = &edge.faces[..] else { return None };
        // The faces run along the edge in opposite directions, so the second leads from its end back.
        let ([p, q, r], [_, _, s]) = (from_edge(&self.faces[first], edge)?, from_edge(&self.faces[second], edge)?);
        Some(Pair { faces: [first, second], corners: [p, s, q, r] })
    }
}

/// The corners of a triangle, from the end of `edge` where the face starts to run along it.
fn from_edge(face: &[usize], edge: &Edge) -> Option<[usize; 3]> {
    let &[a, b, c] = face else { return None };
    [[a, b, c], [b, c, a], [c, a, b]].into_iter().find(|&[from, to, _]| key(from, to) == (edge.a, edge.b))
}

/// An edge and its copies, each once.
fn copies(edge: (usize, usize), symmetry: Option<&Symmetry>) -> Result<BTreeSet<(usize, usize)>> {
    let mut all = BTreeSet::from([edge]);
    if let Some(symmetry) = symmetry {
        let (mut a, mut b) = edge;
        for _ in 1..symmetry.order() {
            (a, b) = (symmetry.image(a)?, symmetry.image(b)?);
            all.insert(key(a, b));
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symmetry::canonical_cycle;
    use crate::{EdgeCrease, primitives::Parameters};
    use cad_geom::det::DetMath;
    use cad_geom::symmetry::{CircularAxis, SymmetryMap};
    use cad_values::Vec3;
    use solidcraft_geom::prelude::*;

    /// A flat sheet of `nx` by `ny` faces of 10 mm about the origin, looking up.
    fn sheet(nx: usize, ny: usize) -> Cage {
        Parameters { kind: "face".into(), segments: [nx, ny, 1], dimensions: [10.0 * nx as f64, 10.0 * ny as f64, 1.0], ..Default::default() }
            .build()
            .unwrap()
    }
    /// Every four-sided face as two triangles, along the diagonal from its first corner or the `other`.
    fn split(cage: &Cage, other: impl Fn(&[usize; 4]) -> bool) -> Cage {
        let halves = |face: &Vec<usize>| {
            let [a, b, c, d] = face[..].try_into().unwrap();
            if other(&[a, b, c, d]) { [vec![b, c, d], vec![b, d, a]] } else { [vec![a, b, c], vec![a, c, d]] }
        };
        Cage { faces: cage.faces.iter().flat_map(halves).collect(), ..cage.clone() }
    }
    fn cage(points: &[[f64; 3]], faces: &[[usize; 3]]) -> Cage {
        Cage {
            points: points.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect(),
            faces: faces.iter().map(|face| face.to_vec()).collect(),
            ..Default::default()
        }
    }
    /// The faces by number, each from its lowest corner on.
    fn faces(cage: &Cage) -> Vec<Vec<usize>> {
        cage.faces.iter().map(|face| canonical_cycle(face.clone()).unwrap()).collect()
    }
    /// What joining makes: the cage, its new faces and the triangles that stay. No point moves.
    fn joined(cage: &Cage, faces: &[usize], symmetry: Option<&Symmetry>) -> (Cage, [usize; 2]) {
        let out = cage.join_triangles(faces, FOLD, symmetry).unwrap();
        assert_eq!(out.cage.points, cage.points);
        assert_eq!(out.cage.faces.len(), cage.faces.len() - out.faces);
        (out.cage, [out.faces, out.left])
    }
    fn refusal(cage: &Cage, faces: &[usize], fold: f64) -> String {
        cage.join_triangles(faces, fold, None).unwrap_err().to_string()
    }

    #[test]
    fn split_rectangles_come_back_whichever_diagonal_they_have() {
        let sheet = sheet(4, 3);
        for other in [0, 1, 2, 3] {
            let (out, counts) = joined(&split(&sheet, |face| face[0] % 4 == other), &[], None);
            assert_eq!((faces(&out), counts), (faces(&sheet), [12, 0]), "{other}");
        }
        // Round a box no pair goes over a corner, and long thin rectangles come back too.
        for dimensions in [[40.0; 3], [100.0, 1.0, 7.0]] {
            let boxed = Parameters { dimensions, segments: [2, 1, 3], ..Default::default() }.build().unwrap();
            let (out, counts) = joined(&split(&boxed, |face| face[0] % 2 == 0), &[], None);
            assert_eq!((faces(&out), counts), (faces(&boxed), [boxed.faces.len(), 0]));
        }
    }

    #[test]
    fn the_rounding_of_a_mesh_file_changes_nothing() {
        // A sheet turned out of the axes and 100 mm away, with the coordinates an STL holds.
        let sheet = sheet(12, 9);
        let mut triangles = split(&sheet, |face| face[0] % 3 == 0);
        for point in &mut triangles.points {
            let [x, y] = [point.x / 3.0, point.y / 3.0];
            *point = Vec3::new(f64::from((2.0 * x - 2.0 * y + 100.0) as f32), f64::from((x + 2.0 * y) as f32), f64::from((2.0 * x + y) as f32));
        }
        for fold in [0.0, FOLD] {
            let out = triangles.join_triangles(&[], fold, None).unwrap();
            assert_eq!((faces(&out.cage), out.left), (faces(&sheet), 0), "{fold}");
        }
    }

    #[test]
    fn only_the_selected_triangles_are_joined_and_the_rest_is_counted() {
        let sheet = sheet(3, 1);
        let mut triangles = split(&sheet, |_| false);
        // The two halves of the first rectangle and one of the second.
        let (out, counts) = joined(&triangles, &[0, 1, 2], None);
        assert_eq!((out.faces.iter().map(Vec::len).collect::<Vec<_>>(), counts), (vec![4, 3, 3, 3, 3], [1, 1]));
        // Four-sided faces among the selected ones are left alone.
        let (all, counts) = joined(&out, &[], None);
        assert_eq!((faces(&all), counts), (faces(&sheet), [2, 0]));
        // A creased diagonal keeps its triangles apart, and a crease between two rectangles stays.
        let diagonal = [triangles.faces[0][0], triangles.faces[0][2]];
        let between = *sheet.edges().unwrap().iter().find(|edge| edge.iter().all(|&id| (sheet.points[id].x - 5.0).abs() < 1e-9)).unwrap();
        triangles.edge_creases = [diagonal, between].map(|edge| EdgeCrease { edge, sharpness: 2.0 }).into();
        let (out, counts) = joined(&triangles, &[], None);
        assert_eq!((out.faces.iter().map(Vec::len).collect::<Vec<_>>(), counts), (vec![3, 3, 4, 4], [2, 2]));
        assert_eq!(out.edge_creases, triangles.edge_creases);
    }

    #[test]
    fn a_fold_above_the_angle_and_a_bad_corner_keep_triangles_apart() {
        // Two halves of a square that meet at 30°.
        let (sin, cos) = f64::to_radians(30.0).det_sin_cos();
        let folded = cage(&[[0., 0., 0.], [10., -10., 0.], [20., 0., 0.], [10., 10. * cos, 10. * sin]], &[[0, 1, 2], [0, 2, 3]]);
        assert!(refusal(&folded, &[], 29.9).contains("meet at more than 29.9°"));
        for fold in [30.0, 90.0] {
            assert_eq!(folded.join_triangles(&[], fold, None).unwrap().faces, 1);
        }
        // A triangle with one neighbour that makes the better corners and one that lies flat: 26° and 32°
        // off a right angle. Folded by 30° the first comes second.
        for (y, z, rest) in [(-8., 0., [1, 4, 2]), (-8. * cos, 8. * sin, [1, 0, 3])] {
            let points = [[0., 0., 0.], [10., 0., 0.], [5., 8., 0.], [5., y, z], [15., 8., 0.]];
            let (out, counts) = joined(&cage(&points, &[[0, 1, 2], [1, 0, 3], [1, 4, 2]]), &[], None);
            assert_eq!((&out.faces[1][..], counts), (&rest[..], [1, 1]));
        }
        // Two flat triangles that make a bigger one, with the middle of a side as a corner.
        let straight = cage(&[[0., 0., 0.], [20., 0., 0.], [0., 20., 0.], [-20., 0., 0.]], &[[0, 1, 2], [0, 2, 3]]);
        assert!(refusal(&straight, &[], 90.0).contains("no two of these triangles fit"));
    }

    #[test]
    fn an_inner_point_keeps_three_edges() {
        // Four triangles meet at every point of an octahedron, 71° from each other. Two pairs at one point
        // would leave it with two edges.
        let [x, y, z] = [[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]];
        let back = |p: [f64; 3]| p.map(|v| -v);
        let solid =
            cage(&[x, back(x), y, back(y), z, back(z)], &[[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]]);
        let out = solid.join_triangles(&[], 75.0, None).unwrap();
        assert_eq!([out.faces, out.left], [2, 4]);
        assert!(out.cage.topology().unwrap().incident.iter().all(|edges| edges.len() >= 3));
    }

    #[test]
    fn copies_are_joined_together_or_not_at_all() {
        // Rectangles on both sides of the plane, with mirrored diagonals. The two halves of the last are selected.
        let sheet = sheet(4, 1);
        let left = |face: &[usize; 4]| face.iter().all(|&id| sheet.points[id].x < 1e-9);
        let triangles = split(&sheet, left);
        let mirror = Symmetry::new(&triangles, 0).unwrap();
        let (out, counts) = joined(&triangles, &[6, 7], Some(&mirror));
        assert_eq!((out.faces.iter().map(Vec::len).collect::<Vec<_>>(), counts), (vec![4, 3, 3, 3, 3, 4], [2, 0]));
        mirror.validate_reflection(&out).unwrap();
        // A pair on both sides of the plane is its own image.
        let across = cage(&[[0., -10., 0.], [10., 0., 0.], [0., 10., 0.], [-10., 0., 0.]], &[[0, 1, 2], [0, 2, 3]]);
        let mirror = Symmetry::new(&across, 0).unwrap();
        assert_eq!(joined(&across, &[0], Some(&mirror)).1, [1, 0]);
        // A triangle on the plane with a neighbour on each side could take only one of them.
        let row = cage(&[[-10., 0., 0.], [10., 0., 0.], [0., 17., 0.], [-20., 17., 0.], [20., 17., 0.]], &[[0, 1, 2], [0, 2, 3], [1, 4, 2]]);
        let mirror = Symmetry::new(&row, 0).unwrap();
        assert!(row.join_triangles(&[], FOLD, Some(&mirror)).is_err());
        assert_eq!(joined(&row, &[], None).1, [1, 1]);
        // Four sectors about the middle of a sheet, whose diagonals all lead there.
        let square = self::sheet(2, 2);
        let middle = square.points.iter().position(|point| point.length() < 1e-9).unwrap();
        let star = split(&square, |face| face[1] == middle || face[3] == middle);
        let axis = CircularAxis::new(Vec3::ZERO, Vec3::Z, 4).unwrap();
        let quarter = Symmetry::of(SymmetryMap::Circular(axis), Vec::new()).rederive(&star).unwrap();
        let (out, counts) = joined(&star, &[0, 1], Some(&quarter));
        assert_eq!((faces(&out), counts), (faces(&square), [4, 0]));
    }

    #[test]
    fn requests_without_triangles_and_bad_angles_are_refused() {
        let sheet = sheet(2, 1);
        assert!(refusal(&sheet, &[], FOLD).contains("no triangles to join"));
        let triangles = split(&sheet, |_| false);
        assert!(refusal(&triangles, &[0], FOLD).contains("no two of these triangles fit"));
        for faces in [vec![0, 0], vec![99]] {
            assert!(refusal(&triangles, &faces, FOLD).contains("select distinct existing faces"));
        }
        for fold in [-1.0, 90.1, f64::NAN, f64::INFINITY] {
            assert!(refusal(&triangles, &[], fold).contains("between 0 and 90"), "{fold}");
        }
        assert_eq!(triangles.join_triangles(&[], 0.0, None).unwrap().faces, 2);
    }
}
