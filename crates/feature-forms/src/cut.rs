//! A cut along picked edges that can turn corners.
use crate::symmetry::Symmetry;
use crate::{Cage, Result, bad, key};
use std::collections::BTreeMap;

impl Cage {
    /// Cuts the cage along edges, each given with a share of the way from its lower point. From edge to
    /// edge the cut runs straight across a face or turns a corner in it. Every face keeps four sides, so
    /// the cut closes into a loop or runs from one open border to another. The points of the cage keep
    /// their places and numbers.
    ///
    /// With mirror `symmetry`, `cuts` holds the edges of the mirror image as well.
    ///
    /// # Errors
    /// An unknown edge; an edge cut at two places; a cut that ends inside the Form, crosses a face twice,
    /// or crosses a face without four sides.
    pub fn cut_along(&self, cuts: &[([usize; 2], f64)], symmetry: Option<&Symmetry>) -> Result<Self> {
        let topology = self.topology()?;
        let mut places = BTreeMap::new();
        for &([a, b], fraction) in cuts {
            let edge = key(a, b);
            if !topology.lookup.contains_key(&edge) {
                return Err(bad("select existing edges"));
            }
            let before = places.insert(edge, (edge.into(), fraction));
            if before.is_some_and(|(_, before): ([usize; 2], f64)| (before - fraction).abs() > 1e-9) {
                return Err(bad("the cut crosses one edge at two places"));
            }
        }
        let (mut out, _) = self.cut_edges(&places)?;
        if let Some(symmetry) = symmetry {
            out.match_partner_creases(&symmetry.rederive(&out)?.partners)?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EdgeCrease, VertexCrease, primitives::Parameters};
    use cad_values::Vec3;
    use solidcraft_geom::prelude::*;

    /// A flat sheet of `nx` by `ny` faces of 10 mm about the origin, looking up.
    fn sheet(nx: usize, ny: usize) -> Cage {
        Parameters { kind: "face".into(), segments: [nx, ny, 1], dimensions: [10.0 * nx as f64, 10.0 * ny as f64, 1.0], ..Default::default() }
            .build()
            .unwrap()
    }
    fn at(cage: &Cage, [x, y]: [f64; 2]) -> usize {
        cage.points.iter().position(|point| point.dist(Vec3::new(x, y, 0.0)) < 1e-9).unwrap_or_else(|| panic!("no point at {x}, {y}"))
    }
    /// A cut of the edge between two places, `share` of the way from the first one.
    fn cut(cage: &Cage, from: [f64; 2], to: [f64; 2], share: f64) -> ([usize; 2], f64) {
        let [a, b] = [from, to].map(|place| at(cage, place));
        ([a, b], if a < b { share } else { 1.0 - share })
    }
    /// The cage after the cut. The old points are where they were, and the faces have four sides, look up
    /// and cover the sheet once.
    fn done(cage: &Cage, cuts: &[([usize; 2], f64)], symmetry: Option<&Symmetry>) -> Cage {
        let out = cage.cut_along(cuts, symmetry).unwrap();
        assert_eq!(out.points[..cage.points.len()], cage.points);
        assert!(out.faces.iter().all(|face| face.len() == 4));
        let areas = |cage: &Cage| -> Vec<f64> {
            let twice = |face: &Vec<usize>| (0..4).map(|i| cage.points[face[i]].cross(cage.points[face[(i + 1) % 4]]).z).sum::<f64>();
            cage.faces.iter().map(twice).collect()
        };
        assert!(areas(&out).iter().all(|&area| area > 0.0));
        assert!((areas(&out).iter().sum::<f64>() - areas(cage).iter().sum::<f64>()).abs() < 1e-9);
        out
    }
    fn refusal(cage: &Cage, cuts: &[([usize; 2], f64)]) -> String {
        cage.cut_along(cuts, None).unwrap_err().to_string()
    }
    /// The four edges around the point in the middle of a sheet, cut at `share` of the way from it.
    fn around_the_middle(cage: &Cage, share: f64) -> Vec<([usize; 2], f64)> {
        [[10.0, 0.0], [0.0, 10.0], [-10.0, 0.0], [0.0, -10.0]].map(|end| cut(cage, [0.0, 0.0], end, share)).to_vec()
    }

    #[test]
    fn a_loop_around_a_point_turns_a_corner_in_every_face() {
        let sheet = sheet(4, 4);
        let out = done(&sheet, &around_the_middle(&sheet, 0.3), None);
        // Four faces became three each.
        assert_eq!((out.faces.len(), out.points.len()), (16 + 4 * 2, 25 + 8));
        for place in [[3.0, 0.0], [3.0, 3.0], [0.0, 3.0], [-3.0, 3.0], [-3.0, 0.0], [-3.0, -3.0], [0.0, -3.0], [3.0, -3.0]] {
            assert!(at(&out, place) >= 25);
        }
        // The new points in the corners join to the far corners of their faces.
        let edges = out.topology().unwrap().lookup;
        assert!(edges.contains_key(&key(at(&out, [3.0, 3.0]), at(&out, [10.0, 10.0]))));
    }

    #[test]
    fn a_cut_from_border_to_border_goes_straight_and_around_a_corner() {
        let sheet = sheet(3, 2);
        // In from the left border, straight across the first face and down in the second.
        let cuts = [
            cut(&sheet, [-15.0, -10.0], [-15.0, 0.0], 0.4),
            cut(&sheet, [-5.0, -10.0], [-5.0, 0.0], 0.4),
            cut(&sheet, [-5.0, -10.0], [5.0, -10.0], 0.2),
        ];
        let out = done(&sheet, &cuts, None);
        assert_eq!((out.faces.len(), out.points.len()), (6 + 1 + 2, 12 + 4));
        at(&out, [-3.0, -6.0]);
        // The order of the picks and their direction change nothing.
        assert_eq!(sheet.cut_along(&[cuts[2], cuts[0], cuts[1]], None).unwrap(), out);
    }

    #[test]
    fn creases_run_on_along_a_cut_edge() {
        let mut sheet = sheet(4, 4);
        let [middle, right] = [at(&sheet, [0.0, 0.0]), at(&sheet, [10.0, 0.0])];
        sheet.edge_creases = vec![EdgeCrease { edge: [middle.min(right), middle.max(right)], sharpness: 3.0 }];
        sheet.vertex_creases = vec![VertexCrease { vertex: middle, sharpness: 2.0 }];
        let out = done(&sheet, &around_the_middle(&sheet, 0.25), None);
        let new = at(&out, [2.5, 0.0]);
        let parts: Vec<_> = out.edge_creases.iter().map(|crease| (crease.edge.contains(&new), crease.sharpness)).collect();
        assert_eq!(parts, [(true, 3.0), (true, 3.0)]);
        // As with Insert Edge, a cut near a sharp point takes a share of its sharpness.
        assert!(out.vertex_creases.contains(&VertexCrease { vertex: new, sharpness: 1.5 }));
        // Between two fully sharp points it is fully sharp, though 10 * 0.92 + 10 * 0.08 rounds to more.
        sheet.vertex_creases = [middle, right].map(|vertex| VertexCrease { vertex, sharpness: 10.0 }).to_vec();
        let out = done(&sheet, &around_the_middle(&sheet, 0.08), None);
        assert!(out.vertex_creases.contains(&VertexCrease { vertex: at(&out, [0.8, 0.0]), sharpness: 10.0 }));
    }

    #[test]
    fn half_a_loop_and_its_mirror_image_close_at_the_plane() {
        let mut sheet = sheet(4, 4);
        // A sharp point beside the plane: the cuts around it round differently on the two sides.
        sheet.vertex_creases = [-10.0, 10.0].map(|x| VertexCrease { vertex: at(&sheet, [x, 0.0]), sharpness: 0.7 }).to_vec();
        let mirror = Symmetry::new(&sheet, 0).unwrap();
        let loop_around = around_the_middle(&sheet, 0.3);
        let out = done(&sheet, &loop_around, Some(&mirror));
        assert_eq!(out.faces.len(), 24);
        mirror.rederive(&out).unwrap().validate_reflection(&out).unwrap();
        // Without the image the right half ends on the plane, inside the Form.
        assert!(refusal(&sheet, &[loop_around[3], loop_around[0], loop_around[1]]).contains("five sides"));
    }

    #[test]
    fn cuts_that_would_leave_other_faces_are_refused_in_words() {
        let sheet = sheet(4, 4);
        let around = around_the_middle(&sheet, 0.3);
        assert!(refusal(&sheet, &around[..3]).contains("close into a loop or run from one open border to another"));
        assert!(refusal(&sheet, &[([0, 999], 0.5)]).contains("select existing edges"));
        // The first edge again, but at another place.
        assert!(refusal(&sheet, &[&around[..], &[(around[0].0, 0.6)]].concat()).contains("one edge at two places"));
        let straight = [[0.0, 10.0], [10.0, 10.0]].map(|x| cut(&sheet, [x[0], 0.0], [x[0], 10.0], 0.5));
        assert!(refusal(&sheet, &[&around[..], &straight[1..]].concat()).contains("more than once"));
        // A face with three sides on the way.
        let mut corner = self::sheet(2, 2);
        let [a, b, c, d] = corner.faces[0][..] else { panic!("four sides") };
        corner.faces[0] = vec![a, b, c];
        corner.faces.push(vec![a, c, d]);
        assert!(refusal(&corner, &around_the_middle(&corner, 0.3)).contains("does not have four sides"));
    }
}
