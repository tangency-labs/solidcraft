//! Facets as polygons at the precision written in the IFC representation context.

use solidcore_record::facets::Component;
pub(super) use solidcraft_kernel::services::faceted_exchange::faces::Faces;
use solidcraft_kernel::services::faceted_exchange::{self, faces};

pub(crate) const PRECISION: f64 = 1e-3;

pub(super) fn source_faces(positions: &[[f64; 3]], triangles: &[[u32; 3]]) -> Result<Faces, String> {
    faces::flat_faces(positions, triangles, PRECISION).map_err(|why| why.to_string())
}

/// The shells `component` is written as: see [`faceted_exchange::component_shells`].
pub(super) fn component_shells(positions: &[[f64; 3]], component: &Component) -> Result<Vec<Faces>, String> {
    faceted_exchange::component_shells(positions, component, PRECISION).map_err(|why| why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::services::faceted_exchange::faces::Polygon;

    fn flat_faces(positions: &[[f64; 3]], triangles: &[[u32; 3]]) -> Faces {
        source_faces(positions, triangles).expect("valid fixture")
    }

    /// A box's 12 triangles, each face with corners of its own as a renderer's mesh has them.
    fn box_mesh(size: [f64; 3]) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let [x, y, z] = size;
        let quads = [
            [[0.0, 0.0, 0.0], [0.0, y, 0.0], [x, y, 0.0], [x, 0.0, 0.0]],
            [[0.0, 0.0, z], [x, 0.0, z], [x, y, z], [0.0, y, z]],
            [[0.0, 0.0, 0.0], [x, 0.0, 0.0], [x, 0.0, z], [0.0, 0.0, z]],
            [[x, 0.0, 0.0], [x, y, 0.0], [x, y, z], [x, 0.0, z]],
            [[x, y, 0.0], [0.0, y, 0.0], [0.0, y, z], [x, y, z]],
            [[0.0, y, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, z], [0.0, y, z]],
        ];
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        for quad in quads {
            let base = positions.len() as u32;
            positions.extend(quad);
            triangles.extend([[base, base + 1, base + 2], [base, base + 2, base + 3]]);
        }
        (positions, triangles)
    }

    fn area(faces: &Faces, ring: &[u32], normal: [f64; 3]) -> f64 {
        let origin = faces.points[ring[0] as usize];
        let local = |k: u32| std::array::from_fn::<_, 3, _>(|i| faces.points[k as usize][i] - origin[i]);
        ring.windows(2)
            .map(|p| {
                let (a, b) = (local(p[0]), local(p[1]));
                (0..3).map(|i| normal[i] * (a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3])).sum::<f64>() / 2.
            })
            .sum()
    }

    #[test]
    fn a_box_is_six_quads_over_eight_corners() {
        let (positions, triangles) = box_mesh([1000.0, 200.0, 2800.0]);
        let faces = flat_faces(&positions, &triangles);
        assert_eq!(faces.points.len(), 8);
        assert_eq!(faces.polygons.len(), 6);
        assert!(faces.polygons.iter().all(|p| p.outer.len() == 4 && p.holes.is_empty()));
        // Each face keeps the way its triangles faced.
        let bottom = &faces.polygons[0];
        assert!((area(&faces, &bottom.outer, [0.0, 0.0, -1.0]) - 200_000.0).abs() < 1e-6);
    }

    #[test]
    fn a_plate_with_a_hole_is_one_face_with_a_hole() {
        let outer = [[0.0, 0.0], [300.0, 0.0], [300.0, 200.0], [0.0, 200.0]];
        let hole = vec![[100.0, 50.0], [100.0, 150.0], [200.0, 150.0], [200.0, 50.0]];
        let (flat, triangles) = crate::geometry::triangulate(&outer, &[hole]);
        // Far from the origin, as a building stands from its site's.
        let positions: Vec<[f64; 3]> = flat.iter().map(|p| [p[0] + 743_000.25, p[1] - 1_043_500.5, 291_300.0]).collect();
        let faces = flat_faces(&positions, &triangles);
        assert_eq!(faces.polygons.len(), 1, "{faces:?}");
        let face = &faces.polygons[0];
        assert_eq!((face.outer.len(), face.holes.len(), face.holes[0].len()), (4, 1, 4));
        // The hole runs against the outline, whichever way the triangles faced.
        let up = [0.0, 0.0, 1.0];
        let (outside, inside) = (area(&faces, &face.outer, up), area(&faces, &face.holes[0], up));
        assert!((outside.abs() - 60_000.0).abs() < 1e-3);
        assert!((inside + 10_000.0 * outside.signum()).abs() < 1e-3);
    }

    #[test]
    fn a_frame_split_a_number_apart_is_one_face_round_its_opening() {
        // A frame round a 1 × 1 opening, its bottom and left sides parted along the corner
        // between them the least a number can be, as solids that only touch are kept apart.
        let at = |x: f64, y: f64| [x + 743_000.25, y - 1_043_500.5, 291_300.0];
        let parted = |[x, y, z]: [f64; 3]| [x.next_up(), y, z];
        let positions = [at(0., 0.), at(3., 0.), at(3., 3.), at(0., 3.), at(1., 1.), at(2., 1.), at(2., 2.), at(1., 2.)];
        let mut positions = positions.to_vec();
        positions.extend([parted(at(0., 0.)), parted(at(1., 1.))]);
        let triangles = [[0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [8, 9, 7], [8, 7, 3]];
        let faces = flat_faces(&positions, &triangles);
        assert_eq!(faces.polygons.len(), 1, "{faces:?}");
        let face = &faces.polygons[0];
        assert_eq!((face.outer.len(), face.holes.len(), face.holes[0].len()), (4, 1, 4), "{faces:?}");
        assert_eq!(faces.points.len(), 8);
        let up = [0., 0., 1.];
        assert!((area(&faces, &face.outer, up) - 9.).abs() < 1e-6);
        assert!((area(&faces, &face.holes[0], up) + 1.).abs() < 1e-6);
    }

    #[test]
    fn a_frame_whose_pieces_touch_on_its_face_is_one_face_round_its_opening() {
        // A frame of four mitred pieces round a 1 × 1 opening. The bottom and the left piece
        // touch along their mitre, so their faces there meet the front at an edge the front has
        // on both sides.
        let at = |x: f64, y: f64, z: f64| [x + 743_000.25, y - 1_043_500.5, 291_300.0 + z];
        let mut positions = vec![at(0., 0., 0.), at(3., 0., 0.), at(3., 3., 0.), at(0., 3., 0.)];
        positions.extend([at(1., 1., 0.), at(2., 1., 0.), at(2., 2., 0.), at(1., 2., 0.), at(1., 1., -1.)]);
        let front = [[0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [0, 4, 7], [0, 7, 3]];
        let mitres = [[0, 4, 8], [4, 0, 8]];
        let faces = flat_faces(&positions, &[front.as_slice(), &mitres].concat());
        assert_eq!(faces.polygons.len(), 3, "{faces:?}");
        let face = &faces.polygons[0];
        assert_eq!((face.outer.len(), face.holes.len(), face.holes[0].len()), (4, 1, 4), "{faces:?}");
        let up = [0., 0., 1.];
        assert!((area(&faces, &face.outer, up) - 9.).abs() < 1e-6);
        assert!((area(&faces, &face.holes[0], up) + 1.).abs() < 1e-6);
    }

    #[test]
    fn a_frame_split_less_than_a_reader_can_tell_keeps_its_triangles() {
        // The frame parted along the corner between its bottom and left sides by more than the
        // least a number can be but less than the file's precision: one face round it would
        // come back to where it passed, as whoever reads the file sees it.
        let at = |x: f64, y: f64| [x + 743_000.25, y - 1_043_500.5, 291_300.0];
        let parted = |[x, y, z]: [f64; 3]| [x + PRECISION / 2.0, y, z];
        let mut positions = vec![at(0., 0.), at(3., 0.), at(3., 3.), at(0., 3.), at(1., 1.), at(2., 1.), at(2., 2.), at(1., 2.)];
        positions.extend([parted(at(0., 0.)), parted(at(1., 1.))]);
        let triangles = [[0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [8, 9, 7], [8, 7, 3]];
        let faces = flat_faces(&positions, &triangles);
        assert_eq!(faces.polygons.len(), 8, "{faces:?}");
        assert!(faces.all_triangles());
    }

    #[test]
    fn blocks_that_touch_keep_their_own_corners() {
        // A block on another, the corners where they meet parted the least a number can be, as
        // a mesh keeps solids that touch apart. Each face stays on its own block's corners, so
        // no edge is run the same way twice.
        let at = |[x, y, z]: [f64; 3]| [x + 743_000.25, y - 1_043_500.5, z + 291_300.0];
        let (below, mut triangles) = box_mesh([1000.0, 1000.0, 1000.0]);
        let (above, top) = box_mesh([1000.0, 1000.0, 1000.0]);
        let mut positions: Vec<[f64; 3]> = below.into_iter().map(at).collect();
        let base = positions.len() as u32;
        positions.extend(above.into_iter().map(|[x, y, z]| {
            let [x, y, z] = at([x, y, z + 1000.0]);
            [if z == 292_300.0 { x.next_up() } else { x }, y, z]
        }));
        triangles.extend(top.iter().map(|t| t.map(|k| k + base)));
        let faces = flat_faces(&positions, &triangles);
        assert_eq!(faces.points.len(), 16, "{faces:?}");
        let mut run = std::collections::HashSet::new();
        for ring in faces.polygons.iter().flat_map(|p| std::iter::once(&p.outer).chain(&p.holes)) {
            for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                assert!(run.insert((*a, *b)), "{faces:?}");
            }
        }
    }

    #[test]
    fn a_face_as_flat_as_a_file_gives_it_is_one_face() {
        // A flight's side, turned off the axes, its corners a hundred-thousandth of a millimetre
        // either side of its plane in turn, as a file's rounding leaves them.
        let mut flight = vec![[0., 0.], [1100., 0.], [1100., 720.]];
        flight.extend([[850., 720.], [850., 540.], [600., 540.], [600., 360.], [350., 360.], [350., 180.], [0., 180.]]);
        let (flat, triangles) = crate::geometry::triangulate(&flight, &[]);
        let (sin, cos) = 17.5f64.to_radians().sin_cos();
        let positions: Vec<[f64; 3]> = flat
            .iter()
            .enumerate()
            .map(|(k, [u, v])| {
                let off = if k % 2 == 0 { 1e-5 } else { -1e-5 };
                [743_000.25 + u * cos + off * sin, -1_043_500.5 + u * sin - off * cos, 291_300.0 + v]
            })
            .collect();
        let faces = flat_faces(&positions, &triangles);
        assert_eq!(faces.polygons.len(), 1, "{faces:?}");
        assert_eq!((faces.polygons[0].outer.len(), faces.polygons[0].holes.len()), (10, 0));
    }

    #[test]
    fn a_fan_loses_its_centre() {
        let mut positions = vec![[0.0, 0.0, 5.0]];
        positions.extend((0..12).map(|k| {
            let angle = k as f64 * std::f64::consts::TAU / 12.0;
            [10.0 * angle.cos(), 10.0 * angle.sin(), 5.0]
        }));
        let triangles: Vec<[u32; 3]> = (0..12).map(|k| [0, 1 + k, 1 + (k + 1) % 12]).collect();
        let faces = flat_faces(&positions, &triangles);
        assert_eq!(faces.polygons.len(), 1);
        assert_eq!(faces.polygons[0].outer.len(), 12);
        assert_eq!(faces.points.len(), 12);
    }

    #[test]
    fn a_crease_and_a_fold_stay_apart() {
        // Two triangles bent a degree along the edge they share.
        let lift = 1000.0 * 1f64.to_radians().tan();
        let bent = [[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0], [0.0, 1000.0, 0.0], [1000.0, 1000.0, lift]];
        let faces = flat_faces(&bent, &[[0, 1, 2], [1, 3, 2]]);
        assert_eq!(faces.polygons.len(), 2);
        assert!(faces.all_triangles());
        // Two on one plane, the second folded back over the first.
        let folded = [[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0], [0.0, 1000.0, 0.0], [500.0, 500.0, 0.0]];
        assert_eq!(flat_faces(&folded, &[[0, 1, 2], [1, 0, 3]]).polygons.len(), 2);
    }

    #[test]
    fn a_region_that_touches_itself_at_a_corner_keeps_its_triangles() {
        // A 3 × 3 grid without its middle and one corner square: the hole meets the notch at a corner.
        let at = |i: u32, j: u32| i * 4 + j;
        let positions: Vec<[f64; 3]> = (0..4).flat_map(|i| (0..4).map(move |j| [j as f64, i as f64, 0.0])).collect();
        let triangles: Vec<[u32; 3]> = (0..3)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .filter(|cell| *cell != (1, 1) && *cell != (2, 2))
            .flat_map(|(i, j)| [[at(i, j), at(i, j + 1), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i + 1, j)]])
            .collect();
        let faces = flat_faces(&positions, &triangles);
        assert_eq!(faces.polygons.len(), 14);
        assert!(faces.all_triangles());
    }

    #[test]
    fn a_triangle_too_thin_to_see_on_a_faces_edge_is_left_beside_it() {
        // A square and, on one of its sides, a triangle of no width that runs on past the
        // square's corner, as a mesh's open edge can leave one: joined with it, the outline
        // would run out past that corner and back over it.
        let at = |x: f64, y: f64| [x + 743_000.25, y - 1_043_500.5, 291_300.0];
        let positions = [at(0., 0.), at(0., -10.), at(10., -10.), at(10., 0.), at(14., 0.)];
        let faces = flat_faces(&positions, &[[0, 1, 2], [0, 2, 3], [3, 4, 0]]);
        let polygon = |outer: Vec<u32>| Polygon { outer, holes: Vec::new() };
        assert_eq!(faces.polygons, vec![polygon(vec![0, 1, 2, 3]), polygon(vec![3, 4, 0])]);
    }

    #[test]
    fn a_hole_nearer_the_outline_than_a_reader_can_tell_opens_onto_it() {
        // The opening comes within half the file's precision of the plate's edge, away from its
        // corners, so whoever reads the file would see the two rings touch. The triangles
        // between them, too thin to see, go beside a face that runs in round the opening.
        let outer = [[0.0, 0.0], [300.0, 0.0], [300.0, 200.0], [0.0, 200.0]];
        let hole = vec![[100.0, PRECISION / 2.0], [100.0, 150.0], [200.0, 150.0], [200.0, PRECISION / 2.0]];
        let (flat, triangles) = crate::geometry::triangulate(&outer, &[hole]);
        let positions: Vec<[f64; 3]> = flat.iter().map(|p| [p[0] + 743_000.25, p[1] - 1_043_500.5, 291_300.0]).collect();
        let faces = flat_faces(&positions, &triangles);
        let joined: Vec<&Polygon> = faces.polygons.iter().filter(|p| p.outer.len() > 3).collect();
        assert_eq!(joined.len(), 1, "{faces:?}");
        assert!(joined[0].holes.is_empty(), "{faces:?}");
        assert!((area(&faces, &joined[0].outer, [0., 0., 1.]).abs() - 45_000.0).abs() < 1.0, "{faces:?}");
    }

    #[test]
    fn broken_triangles_are_left_out() {
        let positions = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let faces = flat_faces(&positions, &[[0, 1, 2], [0, 1, 7], [0, 0, 1]]);
        assert_eq!(faces.polygons, vec![Polygon { outer: vec![0, 1, 2], holes: Vec::new() }]);
        assert_eq!(flat_faces(&positions, &[]), Faces::default());
    }
}
