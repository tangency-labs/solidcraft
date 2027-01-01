//! Inset faces: the selected faces shrink inwards, and a border of four-sided faces fills the gap to
//! their old outline. Where the border's inner points go is the kernel's.
use super::{Cage, EdgeCrease, Result, SubdivisionError, bad, key};
use solidcraft_kernel::form_services::form_cage::{self, InsetCut, InsetWay};
use std::collections::{BTreeMap, BTreeSet};

pub use solidcraft_kernel::form_services::form_cage::InsetWidth;

impl Cage {
    /// Put a border of four-sided faces, `width` wide, inside the selected `faces`. Selected faces
    /// that share an edge are inset together, as one area; with `each` every face has a border of its
    /// own. The open boundary of the Form counts as outline too.
    ///
    /// Every selected face keeps its number and takes the inner points of the border; the border's
    /// faces and inner points come last. No point moves, so all keep their numbers.
    ///
    /// At a point of the outline the new point goes along the cage edge that leads inwards, the
    /// middle one of several, or the creased one of the two in the middle. Otherwise it goes into the
    /// corner of the one face there, or of the middle one. A crease that ends at a point of the outline
    /// runs on from there to its new point.
    ///
    /// # Errors
    /// No face, one the cage does not have or that is given twice; faces without an outline, which
    /// are all of a closed cage or of a closed part of it; a corner of the outline in a face that has not four sides; a width
    /// that is not above 0, or leaves no room.
    pub fn inset_faces(&self, faces: &[usize], width: InsetWidth, each: bool) -> Result<Self> {
        self.validate()?;
        let selected = self.selected_faces(faces)?;
        // The selected face that has an edge in this direction.
        let mut left = BTreeMap::new();
        for &id in &selected {
            let ring = &self.faces[id];
            left.extend(ring.iter().zip(ring.iter().cycle().skip(1)).map(|(&a, &b)| ([a, b], id)));
        }
        let outline = |a: usize, b: usize| each || !left.contains_key(&[b, a]);
        // From the faces on the outline to those beside them. One that is not reached belongs to a closed
        // part of the Form that is selected as a whole, and would stay as it is.
        let mut reached: BTreeSet<_> = left.iter().filter(|&(&[a, b], _)| outline(a, b)).map(|(_, &face)| face).collect();
        let mut pending: Vec<_> = reached.iter().copied().collect();
        while let Some(face) = pending.pop() {
            let ring = &self.faces[face];
            for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                pending.extend(left.get(&[b, a]).filter(|&&beside| reached.insert(beside)));
            }
        }
        if reached.len() < selected.len() {
            return Err(bad("the selected faces cover the whole Form, or all of a separate part of it, and have no outline there; select fewer, \
                            or inset each face on its own"));
        }
        let creased: BTreeSet<_> = self.edge_creases.iter().map(|crease| key(crease.edge[0], crease.edge[1])).collect();
        let mut cuts = Vec::new();
        // The new point that takes the place of a point in a selected face.
        let mut inner = BTreeMap::new();
        for (&[point, _], &first) in left.iter().filter(|&(&[a, b], _)| outline(a, b)) {
            // The selected faces about the point, from this edge of the outline to the next one, and
            // the edges between them.
            let (mut fan, mut between) = (Vec::new(), Vec::new());
            let mut face = first;
            loop {
                let ring = &self.faces[face];
                let corner = ring.iter().position(|&corner| corner == point).ok_or_else(|| bad("missing corner of a face"))?;
                let around: Vec<_> = ring.iter().cycle().skip(corner).take(ring.len()).copied().collect();
                let at = around[around.len() - 1];
                fan.push(around);
                inner.insert((face, point), self.points.len() + cuts.len());
                if outline(at, point) {
                    break;
                }
                between.push(at);
                face = left.get(&[point, at]).copied().ok_or_else(|| bad("missing face beside an edge"))?;
            }
            let middle = between.len() / 2;
            let pair = &between[middle.saturating_sub(1)..between.len().min(middle + 1)];
            let sharp: Vec<_> = pair.iter().copied().filter(|&end| creased.contains(&key(point, end))).collect();
            let way = match (&fan[middle][..], &sharp[..]) {
                _ if between.len() % 2 == 1 => InsetWay::Along(between[middle]),
                (_, &[end]) => InsetWay::Along(end),
                (&[_, next, opposite, before], _) => InsetWay::Into([next, opposite, before]),
                (corner, _) => {
                    return Err(SubdivisionError(format!(
                        "the selected faces have a corner at point {point} in a face with {} sides; an inset can turn only in a face with four",
                        corner.len()
                    )));
                }
            };
            cuts.push(InsetCut { point, way });
        }
        let placed = form_cage::inset_points(&self.points, &cuts, width).map_err(|error| bad(&error.to_string()))?.map_err(|no_room| {
            // A length is rounded down, but not for noise in its last digits.
            let limit = match width {
                InsetWidth::Share(_) => format!("{} %", no_room.limit * 100.0),
                InsetWidth::Length(_) => format!("{} mm", ((no_room.limit + 1e-9) * 1e4).floor() / 1e4),
            };
            SubdivisionError(format!("the inset is too wide: its width must be below {limit} here"))
        })?;
        // A point as a selected face has it now.
        let now = |face: usize, point: usize| inner.get(&(face, point)).copied().unwrap_or(point);
        let mut out = self.clone();
        out.points.extend(placed);
        for &id in &selected {
            for point in out.faces.get_mut(id).into_iter().flatten() {
                *point = now(id, *point);
            }
        }
        for (&[a, b], &face) in left.iter().filter(|&(&[a, b], _)| outline(a, b)) {
            out.faces.push(vec![a, b, now(face, b), now(face, a)]);
        }
        // An inner edge now lies between new points. Its crease reaches the old ones over the border,
        // the sharpest where several end at one point.
        out.edge_creases.clear();
        let mut across = BTreeMap::new();
        for crease in &self.edge_creases {
            let [a, b] = crease.edge;
            let Some(&face) = left.get(&[a, b]).filter(|_| !outline(a, b)) else {
                out.edge_creases.push(crease.clone());
                continue;
            };
            let sharpness = crease.sharpness;
            out.edge_creases.push(EdgeCrease { edge: [now(face, a), now(face, b)], sharpness });
            for point in [a, b].into_iter().filter(|&point| now(face, point) != point) {
                let sharpest = across.entry([point, now(face, point)]).or_insert(sharpness);
                *sharpest = sharpness.max(*sharpest);
            }
        }
        out.edge_creases.extend(across.into_iter().map(|(edge, sharpness)| EdgeCrease { edge, sharpness }));
        out.finish_edit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{VertexCrease, primitive};
    use cad_values::Vec3;
    use solidcraft_geom::prelude::*;

    /// A flat sheet of 4 by 4 faces of 10 mm about the origin.
    fn sheet() -> Cage {
        primitive("plane", 40.0, 4).unwrap()
    }
    fn boxed(segments: [usize; 3]) -> Cage {
        crate::primitives::Parameters { dimensions: [40.0; 3], segments, ..Default::default() }.build().unwrap()
    }
    fn at(cage: &Cage, [x, y, z]: [f64; 3]) -> usize {
        cage.points.iter().position(|point| point.dist(Vec3::new(x, y, z)) < 1e-9).unwrap_or_else(|| panic!("no point at {x}, {y}, {z}"))
    }
    /// The faces whose middles lie at these places.
    fn faces(cage: &Cage, middles: &[[f64; 3]]) -> Vec<usize> {
        let middle = |face: &Vec<usize>| face.iter().fold(Vec3::ZERO, |sum, &id| sum + cage.points[id]) / face.len() as f64;
        let find = |&[x, y, z]: &[f64; 3]| cage.faces.iter().position(|face| middle(face).dist(Vec3::new(x, y, z)) < 1e-9);
        middles.iter().map(|at| find(at).unwrap_or_else(|| panic!("no face at {at:?}"))).collect()
    }
    /// The inset cage: no point has moved, and the faces that are not selected are as they were.
    fn inset(cage: &Cage, faces: &[usize], width: InsetWidth, each: bool) -> Cage {
        let out = cage.inset_faces(faces, width, each).unwrap();
        assert_eq!(out.points[..cage.points.len()], cage.points[..]);
        for (id, face) in cage.faces.iter().enumerate() {
            assert!(faces.contains(&id) || out.faces[id] == *face, "face {id}");
        }
        out
    }
    fn refusal(cage: &Cage, faces: &[usize], width: InsetWidth) -> String {
        cage.inset_faces(faces, width, false).unwrap_err().to_string()
    }
    /// The limit that the refusal of a width that leaves no room names.
    fn limit(cage: &Cage, faces: &[usize], width: InsetWidth, each: bool) -> String {
        let refusal = cage.inset_faces(faces, width, each).unwrap_err().to_string();
        let limit =
            refusal.strip_prefix("subdivision: the inset is too wide: its width must be below ").and_then(|limit| limit.strip_suffix(" here"));
        limit.unwrap_or_else(|| panic!("{refusal}")).to_owned()
    }
    /// How many points and faces a cage has, and that all its faces have four sides.
    fn counts(cage: &Cage) -> [usize; 2] {
        assert!(cage.faces.iter().all(|face| face.len() == 4));
        [cage.points.len(), cage.faces.len()]
    }
    fn micro(points: impl IntoIterator<Item = [f64; 3]>) -> BTreeSet<[i64; 3]> {
        points.into_iter().map(|p| p.map(|v| (v * 1e6).round() as i64)).collect()
    }
    /// The new points of `out`, which come after those of `cage`.
    fn new(cage: &Cage, out: &Cage) -> BTreeSet<[i64; 3]> {
        micro(out.points[cage.points.len()..].iter().map(|p| [p.x, p.y, p.z]))
    }

    #[test]
    fn one_face_gets_a_border_of_four_faces() {
        let sheet = sheet();
        let face = faces(&sheet, &[[5.0, 5.0, 0.0]]);
        let out = inset(&sheet, &face, InsetWidth::Length(2.0), false);
        assert_eq!((counts(&sheet), counts(&out)), ([25, 16], [29, 20]));
        assert_eq!(new(&sheet, &out), micro([[2.0, 2.0, 0.0], [8.0, 2.0, 0.0], [8.0, 8.0, 0.0], [2.0, 8.0, 0.0]]));
        // The selected face is the small one in the middle, and all faces still look the same way.
        assert_eq!(faces(&out, &[[5.0, 5.0, 0.0]]), face);
        assert_eq!(out.boundary_loops().unwrap(), sheet.boundary_loops().unwrap());
        // A share of the edges: a quarter of 10 mm.
        let out = inset(&sheet, &face, InsetWidth::Share(0.25), false);
        assert_eq!(new(&sheet, &out), micro([[2.5, 2.5, 0.0], [7.5, 2.5, 0.0], [7.5, 7.5, 0.0], [2.5, 7.5, 0.0]]));
        // Its corners move toward each other: half of an edge is the limit.
        assert_eq!(limit(&sheet, &face, InsetWidth::Length(6.0), false), "5 mm");
        assert_eq!(limit(&sheet, &face, InsetWidth::Share(0.5), false), "50 %");
    }

    #[test]
    fn neighbours_are_inset_together_or_each_on_its_own() {
        // The four middle faces: one area of 20 by 20 mm, or four of 10 by 10.
        let sheet = sheet();
        let middle = faces(&sheet, &[[-5.0, -5.0, 0.0], [5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [-5.0, 5.0, 0.0]]);
        let together = inset(&sheet, &middle, InsetWidth::Length(3.0), false);
        assert_eq!(counts(&together), [33, 24]);
        let around = [[-1.0, -1.0], [0.0, -1.0], [1.0, -1.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [-1.0, 1.0], [-1.0, 0.0]];
        assert_eq!(new(&sheet, &together), micro(around.map(|[x, y]| [x * 7.0, y * 7.0, 0.0])));
        // The middle edges have all their length here: nothing comes from the other end.
        assert_eq!(limit(&sheet, &middle, InsetWidth::Length(12.0), false), "10 mm");
        let each = inset(&sheet, &middle, InsetWidth::Length(3.0), true);
        assert_eq!(counts(&each), [41, 32]);
        let corners = [-7.0, -3.0, 3.0, 7.0].map(|x| [-7.0, -3.0, 3.0, 7.0].map(|y| [x, y, 0.0])).concat();
        assert_eq!(new(&sheet, &each), micro(corners));
        assert_eq!(limit(&sheet, &middle, InsetWidth::Length(12.0), true), "5 mm");
        // The order of the picks makes no difference.
        let turned: Vec<_> = middle.iter().rev().copied().collect();
        assert_eq!(inset(&sheet, &turned, InsetWidth::Length(3.0), false), together);
    }

    #[test]
    fn an_outline_that_turns_outwards_keeps_the_width_on_both_sides() {
        // Three faces around the point (0, 0): the outline turns outwards there, between two inner
        // edges, and the new point goes into the face between those.
        let sheet = sheet();
        let three = faces(&sheet, &[[5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [-5.0, 5.0, 0.0]]);
        let out = inset(&sheet, &three, InsetWidth::Length(2.0), false);
        assert_eq!(counts(&out), [33, 24]);
        let expected = [[2.0, -8.0], [8.0, -8.0], [8.0, 0.0], [8.0, 8.0], [0.0, 8.0], [-8.0, 8.0], [-8.0, 2.0], [2.0, 2.0]];
        assert_eq!(new(&sheet, &out), micro(expected.map(|[x, y]| [x, y, 0.0])));
    }

    #[test]
    fn areas_that_touch_at_a_point_and_the_rim_have_outlines_of_their_own() {
        // Two faces with only the point (0, 0) in common, and one in the corner of the sheet.
        let sheet = sheet();
        let apart = faces(&sheet, &[[-5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [15.0, 15.0, 0.0]]);
        let out = inset(&sheet, &apart, InsetWidth::Length(1.0), false);
        assert_eq!(counts(&out), [37, 28]);
        let square = |low: f64| [[low + 1.0, low + 1.0], [low + 9.0, low + 1.0], [low + 9.0, low + 9.0], [low + 1.0, low + 9.0]];
        assert_eq!(new(&sheet, &out), micro([square(-10.0), square(0.0), square(10.0)].concat().into_iter().map(|[x, y]| [x, y, 0.0])));
        // The whole sheet: its rim is its outline.
        let all: Vec<_> = (0..16).collect();
        let out = inset(&sheet, &all, InsetWidth::Length(4.0), false);
        assert_eq!(counts(&out), [41, 32]);
        assert_eq!(out.boundary_loops().unwrap().len(), 1);
    }

    #[test]
    fn a_face_of_a_box_is_inset_and_the_box_stays_closed() {
        let cage = boxed([1, 1, 1]);
        let top = faces(&cage, &[[0.0, 0.0, 20.0]]);
        let once = inset(&cage, &top, InsetWidth::Length(5.0), false);
        assert_eq!(counts(&once), [12, 10]);
        assert_eq!(new(&cage, &once), micro([[-15.0, -15.0, 20.0], [15.0, -15.0, 20.0], [15.0, 15.0, 20.0], [-15.0, 15.0, 20.0]]));
        assert!(once.boundary_loops().unwrap().is_empty());
        // The same face again, now 30 mm wide.
        let twice = inset(&once, &top, InsetWidth::Share(0.1), false);
        assert_eq!(new(&once, &twice), micro([[-12.0, -12.0, 20.0], [12.0, -12.0, 20.0], [12.0, 12.0, 20.0], [-12.0, 12.0, 20.0]]));
        // Two faces across an edge: on that edge the border goes along it.
        let two = faces(&cage, &[[0.0, 0.0, 20.0], [20.0, 0.0, 0.0]]);
        let out = inset(&cage, &two, InsetWidth::Length(5.0), false);
        assert_eq!(counts(&out), [14, 12]);
        let expected =
            [[-15.0, -15.0, 20.0], [-15.0, 15.0, 20.0], [20.0, -15.0, 20.0], [20.0, 15.0, 20.0], [20.0, -15.0, -15.0], [20.0, 15.0, -15.0]];
        assert_eq!(new(&cage, &out), micro(expected));
        // All faces of a closed cage have no outline, but each has its own.
        let all: Vec<_> = (0..6).collect();
        assert!(refusal(&cage, &all, InsetWidth::Length(5.0)).contains("have no outline"));
        assert_eq!(counts(&inset(&cage, &all, InsetWidth::Length(5.0), true)), [32, 30]);
    }

    /// The creases of a cage: their sharpness, and where in x and y their ends lie.
    fn creases(cage: &Cage) -> Vec<(i64, [(i64, i64); 2])> {
        let place = |id: usize| (cage.points[id].x.round() as i64, cage.points[id].y.round() as i64);
        let mut all: Vec<_> = cage.edge_creases.iter().map(|c| (c.sharpness as i64, c.edge.map(place))).collect();
        all.iter_mut().for_each(|(_, ends)| ends.sort_unstable());
        all.sort_unstable();
        all
    }

    #[test]
    fn creases_stay_on_the_outline_and_run_on_over_the_border() {
        let mut sheet = sheet();
        let two = faces(&sheet, &[[-5.0, 5.0, 0.0], [5.0, 5.0, 0.0]]);
        let [low, high, right, out] = [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [10.0, 0.0, 0.0], [0.0, -10.0, 0.0]].map(|p| at(&sheet, p));
        sheet.edge_creases = vec![
            EdgeCrease { edge: [low, high], sharpness: 3.0 },
            EdgeCrease { edge: [low, right], sharpness: 4.0 },
            EdgeCrease { edge: [out, low], sharpness: 5.0 },
        ];
        sheet.vertex_creases = vec![VertexCrease { vertex: low, sharpness: 6.0 }];
        let together = inset(&sheet, &two, InsetWidth::Length(2.0), false);
        assert_eq!(
            creases(&together),
            [(3, [(0, 0), (0, 2)]), (3, [(0, 2), (0, 8)]), (3, [(0, 8), (0, 10)]), (4, [(0, 0), (10, 0)]), (5, [(0, -10), (0, 0)])]
        );
        assert_eq!(together.vertex_creases, sheet.vertex_creases);
        // With a border for each face the edge between the two is part of both outlines.
        let each = inset(&sheet, &two, InsetWidth::Length(2.0), true);
        assert_eq!(creases(&each), [(3, [(0, 0), (0, 10)]), (4, [(0, 0), (10, 0)]), (5, [(0, -10), (0, 0)])]);
    }

    #[test]
    fn where_the_outline_turns_outwards_the_new_point_stays_on_a_crease() {
        // Three faces around (0, 0), with inner edges up and to the right of it. The one up is creased.
        let mut sheet = sheet();
        let three = faces(&sheet, &[[5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [-5.0, 5.0, 0.0]]);
        let [middle, up, right] = [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [10.0, 0.0, 0.0]].map(|p| at(&sheet, p));
        sheet.edge_creases = vec![EdgeCrease { edge: [up, middle], sharpness: 3.0 }];
        let out = inset(&sheet, &three, InsetWidth::Length(2.0), false);
        assert_eq!(creases(&out), [(3, [(0, 0), (0, 2)]), (3, [(0, 2), (0, 8)]), (3, [(0, 8), (0, 10)])]);
        // With both creased it goes into the face between them, and the sharper one runs on.
        sheet.edge_creases.push(EdgeCrease { edge: [middle, right], sharpness: 4.0 });
        let out = inset(&sheet, &three, InsetWidth::Length(2.0), false);
        let expected = [(3, [(0, 8), (0, 10)]), (3, [(2, 2), (0, 8)]), (4, [(0, 0), (2, 2)]), (4, [(2, 2), (8, 0)]), (4, [(8, 0), (10, 0)])].map(
            |(sharpness, mut ends)| {
                ends.sort_unstable();
                (sharpness, ends)
            },
        );
        assert_eq!(creases(&out).into_iter().collect::<BTreeSet<_>>(), expected.into());
        // On the creased front edge of a box: both faces on top and one in front. The edge stays whole.
        let mut cage = boxed([2, 1, 1]);
        let [left, middle, right] = [-20.0, 0.0, 20.0].map(|x| at(&cage, [x, -20.0, 20.0]));
        cage.edge_creases = vec![EdgeCrease { edge: [left, middle], sharpness: 10.0 }, EdgeCrease { edge: [middle, right], sharpness: 10.0 }];
        let three = faces(&cage, &[[-10.0, 0.0, 20.0], [10.0, 0.0, 20.0], [10.0, -20.0, 0.0]]);
        let out = inset(&cage, &three, InsetWidth::Length(5.0), false);
        assert!(new(&cage, &out).contains(&[5_000_000, -20_000_000, 20_000_000]));
        assert!(out.points.iter().filter(|p| p.y > -20.0 && p.y < -10.0).all(|p| p.x < 0.0 && p.z == 20.0));
    }

    #[test]
    fn a_ring_of_faces_gets_two_borders_and_its_faces_feed_the_next_tool() {
        // Eight faces around a hole in the middle of a 3 by 3 sheet of 30 mm.
        let sheet = primitive("plane", 30.0, 3).unwrap();
        let hole = faces(&sheet, &[[0.0, 0.0, 0.0]]);
        let ring: Vec<_> = (0..9).filter(|id| !hole.contains(id)).collect();
        let out = inset(&sheet, &ring, InsetWidth::Length(2.0), false);
        // 12 points and faces outside, 4 around the hole.
        assert_eq!((counts(&sheet), counts(&out)), ([16, 9], [32, 25]));
        let around_the_hole = [[-7.0, -7.0, 0.0], [7.0, -7.0, 0.0], [7.0, 7.0, 0.0], [-7.0, 7.0, 0.0]];
        assert!(new(&sheet, &out).is_superset(&micro(around_the_hole)));
        let raised = out.extrude_faces(&ring, Vec3::new(0.0, 0.0, 5.0)).unwrap();
        assert_eq!(raised.points.iter().filter(|p| p.z == 5.0).count(), 16);
    }

    #[test]
    fn faces_that_cannot_be_inset_are_refused_in_words() {
        let sheet = sheet();
        for bad in [vec![], vec![3, 3], vec![16]] {
            assert_eq!(refusal(&sheet, &bad, InsetWidth::Share(0.25)), "subdivision: select distinct existing faces", "{bad:?}");
        }
        for width in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(refusal(&sheet, &[5], InsetWidth::Share(width)).contains("must be above 0"));
            assert!(refusal(&sheet, &[5], InsetWidth::Length(width)).contains("must be above 0"));
        }
        // All of a closed Form has no outline, nor has all of one of two boxes, whatever else is selected.
        let mut other = boxed([1, 1, 1]);
        other.points.iter_mut().for_each(|point| point.x += 100.0);
        let pair = boxed([1, 1, 1]).disjoint_union(&other).unwrap();
        for all in [(0..12).collect::<Vec<_>>(), (0..6).collect(), (0..7).collect()] {
            assert!(refusal(&pair, &all, InsetWidth::Share(0.25)).contains("have no outline there"), "{all:?}");
            assert_eq!(counts(&inset(&pair, &all, InsetWidth::Share(0.25), true)), [16 + 4 * all.len(), 12 + 4 * all.len()]);
        }
        // Five faces of a box have the edges of the sixth for an outline.
        assert_eq!(counts(&inset(&pair, &[0, 1, 2, 3, 4], InsetWidth::Share(0.25), false)), [20, 16]);
        // A corner in a face with five sides has no opposite corner to go toward.
        let mut wedge = boxed([1, 1, 1]);
        let top = faces(&wedge, &[[0.0, 0.0, 20.0]]);
        let [a, b] = [[-20.0, -20.0, 20.0], [20.0, -20.0, 20.0]].map(|p| at(&wedge, p));
        let id = wedge.points.len();
        wedge.points.push(Vec3::new(0.0, -20.0, 20.0));
        for face in &mut wedge.faces {
            if let Some(corner) = (0..4).find(|&k| key(face[k], face[(k + 1) % 4]) == key(a, b)) {
                face.insert(corner + 1, id);
            }
        }
        assert!(refusal(&wedge, &top, InsetWidth::Share(0.25)).ends_with("in a face with 5 sides; an inset can turn only in a face with four"));
    }

    #[test]
    fn a_mirrored_selection_gives_a_mirrored_inset() {
        // Two faces across the plane x = 0, and two apart on either side of it.
        let sheet = sheet();
        let symmetry = crate::symmetry::Symmetry::new(&sheet, 0).unwrap();
        for (middles, points) in [([[-5.0, 5.0, 0.0], [5.0, 5.0, 0.0]], 6), ([[-15.0, 5.0, 0.0], [15.0, 5.0, 0.0]], 8)] {
            let out = inset(&sheet, &faces(&sheet, &middles), InsetWidth::Length(2.0), false);
            assert_eq!(out.points.len(), 25 + points);
            symmetry.rederive(&out).unwrap().validate_reflection(&out).unwrap();
        }
    }
}
