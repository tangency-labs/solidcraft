//! Slide Edge: which cage edge each point of the selected edges slides along, and which point lies
//! behind it for a way that follows the cage's curve. The positions are the kernel's.
use super::{Cage, Result, SubdivisionError, bad, key};
use cad_values::Vec3;
use solidcraft_kernel::form_services::form_cage;
use std::collections::{BTreeMap, BTreeSet};

pub use solidcraft_kernel::form_services::form_cage::{SlideAmount, SlideRail, TooFar};

impl Cage {
    /// The way of each point of `edges`, in their order along the path.
    ///
    /// `edges` are one path or one closed loop of cage edges. Read from the first point of the first
    /// edge to its second, they slide toward the face that has the edge in that direction, or with
    /// `back` toward the face on the other side. A point between two of the edges slides along the
    /// one cage edge that lies between them on that side. An end of the path slides along the edge
    /// of the face on that side that meets its selected edge there.
    ///
    /// With `curved`, each rail also names the point behind: the other end of the one edge on the
    /// other side, for a way that follows the curve through the three points. A sharp point, a point
    /// of a selected edge with a crease and a point with no single edge behind it get none, and
    /// slide straight along their edge.
    ///
    /// # Errors
    /// No edge, one that is not in the cage or is given twice; edges that branch or are not
    /// connected; an edge with no face on that side; a point with no edge on that side, or with
    /// more than one.
    pub fn slide_rails(&self, edges: &[[usize; 2]], back: bool, curved: bool) -> Result<Vec<SlideRail>> {
        self.validate()?;
        // For every edge as a face runs along it: the corner of the face before it and the one after it.
        let mut beside = BTreeMap::new();
        for face in &self.faces {
            let around = || face.iter().copied().cycle();
            let corners = around().skip(face.len().saturating_sub(1)).zip(around()).zip(around().skip(1)).zip(around().skip(2));
            for (((before, from), to), after) in corners.take(face.len()) {
                beside.insert([from, to], [before, after]);
            }
        }
        let picked: BTreeSet<_> = edges.iter().map(|&[a, b]| key(a, b)).collect();
        let Some(&[first, second]) = edges.first() else {
            return Err(bad("select edges to slide"));
        };
        if picked.len() != edges.len() || edges.iter().any(|&[a, b]| !beside.contains_key(&[a, b]) && !beside.contains_key(&[b, a])) {
            return Err(bad("select distinct existing cage edges"));
        }
        let mut ends: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &(a, b) in &picked {
            ends.entry(a).or_default().push(b);
            ends.entry(b).or_default().push(a);
        }
        if let Some((point, _)) = ends.iter().find(|(_, ends)| ends.len() > 2) {
            return Err(SubdivisionError(format!("the selected edges branch at point {point}; slide one path or one loop at a time")));
        }
        // From the first edge on to the end of the path, or once around the loop.
        let on = |chain: &mut Vec<usize>| {
            for _ in 0..picked.len() {
                let (Some(&at), from) = (chain.last(), chain.iter().rev().nth(1)) else { break };
                let Some(&to) = ends.get(&at).and_then(|ends| ends.iter().find(|&end| Some(end) != from)) else { break };
                if chain.first() == Some(&to) {
                    return true;
                }
                chain.push(to);
            }
            false
        };
        let mut chain = vec![first, second];
        let closed = on(&mut chain);
        if !closed {
            // And from the first point back to the other end.
            chain.reverse();
            on(&mut chain);
            chain.reverse();
        }
        if chain.len() != picked.len() + usize::from(!closed) {
            return Err(bad("the selected edges are not connected; slide one path or one loop at a time"));
        }
        if back {
            chain.reverse();
        }
        let sharp: BTreeSet<_> = (self.vertex_creases.iter().filter(|crease| crease.sharpness > 0.0).map(|crease| crease.vertex))
            .chain(
                self.edge_creases
                    .iter()
                    .filter(|crease| crease.sharpness > 0.0 && picked.contains(&key(crease.edge[0], crease.edge[1])))
                    .flat_map(|crease| crease.edge),
            )
            .collect();
        // The corners before and after an edge in the face on its left.
        let left = |from: usize, to: usize| beside.get(&[from, to]).copied();
        let open = |a: usize, b: usize| {
            SubdivisionError(format!("edge {a}-{b} has no face on that side: it is on the Form's open boundary; slide it the other way"))
        };
        let last = chain.len().saturating_sub(1);
        let mut rails = Vec::with_capacity(chain.len());
        for (index, &point) in chain.iter().enumerate() {
            let around = |step: usize| chain.get((index + step) % chain.len()).copied();
            let before = if index > 0 || closed { around(last) } else { None };
            let after = if index < last || closed { around(1) } else { None };
            // On the side the points slide to: the edge after the one that comes in, and the edge before the one that goes out.
            let coming = before.map(|before| left(before, point).map(|[_, next]| next).ok_or_else(|| open(before, point))).transpose()?;
            let going = after.map(|after| left(point, after).map(|[previous, _]| previous).ok_or_else(|| open(point, after))).transpose()?;
            let toward = match (coming, going) {
                (Some(next), Some(_)) if Some(next) == after => {
                    return Err(SubdivisionError(format!(
                        "point {point} has no edge to slide along on that side: the selected edges turn a corner of one face there"
                    )));
                }
                (Some(next), Some(previous)) if next != previous => {
                    return Err(SubdivisionError(format!("point {point} has more than one edge on that side; it needs exactly one to slide along")));
                }
                (Some(toward), _) | (None, Some(toward)) => toward,
                (None, None) => return Err(bad("select edges to slide")),
            };
            // On the other side, read the other way along the path.
            let coming = after.and_then(|after| left(after, point)).map(|[_, next]| next);
            let going = before.and_then(|before| left(point, before)).map(|[previous, _]| previous);
            let behind = match (before, after) {
                _ if !curved || sharp.contains(&point) => None,
                (Some(_), Some(_)) => coming.zip(going).filter(|(next, previous)| next == previous).map(|(next, _)| next),
                (None, _) => coming,
                (_, None) => going,
            };
            rails.push(SlideRail { point, toward, behind: behind.filter(|&behind| behind != toward) });
        }
        Ok(rails)
    }
}

/// Where a slide by `amount` puts each point of `rails`, from the places `points` gives every point
/// of the cage (control or surface points alike): each with where it ends, in the order of `rails`.
/// A distance that is not shorter than every edge the points slide along gives [`TooFar`], with
/// the length of the shortest of them.
pub fn slide_points(points: &[Vec3], rails: &[SlideRail], amount: SlideAmount) -> Result<std::result::Result<Vec<(usize, Vec3)>, TooFar>> {
    form_cage::slide_points(points, rails, amount).map_err(|error| bad(&error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive;
    use solidcraft_geom::prelude::*;

    /// The point of `cage` at (x, y, z).
    fn at(cage: &Cage, [x, y, z]: [f64; 3]) -> usize {
        cage.points.iter().position(|point| point.dist(Vec3::new(x, y, z)) < 1e-9).unwrap()
    }

    /// A flat sheet of 4 by 4 faces of 10 mm about the origin, its faces anticlockwise seen from +Z.
    fn sheet() -> Cage {
        let sheet = primitive("plane", 40.0, 4).unwrap();
        let first = &sheet.faces[0];
        let [a, b, c] = [first[0], first[1], first[2]].map(|id| sheet.points[id]);
        assert!((b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x) > 0.0 && sheet.points.iter().all(|point| point.z == 0.0));
        sheet
    }

    /// The edges of `sheet` along the row y, from x to x + 10 for each of `from`.
    fn row(sheet: &Cage, y: f64, from: &[f64]) -> Vec<[usize; 2]> {
        from.iter().map(|&x| [at(sheet, [x, y, 0.0]), at(sheet, [x + 10.0, y, 0.0])]).collect()
    }

    fn rail(cage: &Cage, point: [f64; 3], toward: [f64; 3], behind: Option<[f64; 3]>) -> SlideRail {
        SlideRail { point: at(cage, point), toward: at(cage, toward), behind: behind.map(|behind| at(cage, behind)) }
    }

    fn refusal(cage: &Cage, edges: &[[usize; 2]], back: bool) -> String {
        cage.slide_rails(edges, back, true).unwrap_err().to_string()
    }

    #[test]
    fn a_row_across_a_sheet_slides_to_the_left_of_its_first_edge_and_back_to_the_right() {
        let sheet = sheet();
        // The whole row y = 0, read toward +X: with the faces anticlockwise from +Z, the face that
        // has an edge in that direction lies toward +Y.
        let edges = row(&sheet, 0.0, &[-20.0, -10.0, 0.0, 10.0]);
        let xs = [-20.0, -10.0, 0.0, 10.0, 20.0];
        let rails = sheet.slide_rails(&edges, false, true).unwrap();
        assert_eq!(rails, xs.map(|x| rail(&sheet, [x, 0.0, 0.0], [x, 10.0, 0.0], Some([x, -10.0, 0.0]))));
        // Back: the path is read the other way, toward -Y.
        let back = sheet.slide_rails(&edges, true, true).unwrap();
        let mut expected = xs.map(|x| rail(&sheet, [x, 0.0, 0.0], [x, -10.0, 0.0], Some([x, 10.0, 0.0])));
        expected.reverse();
        assert_eq!(back, expected);
        // Straight: no point behind.
        let straight = sheet.slide_rails(&edges, false, false).unwrap();
        assert_eq!(straight, xs.map(|x| rail(&sheet, [x, 0.0, 0.0], [x, 10.0, 0.0], None)));
        // The first edge gives the direction wherever it is in the list and whichever edges follow:
        // read toward -X, the same row slides toward -Y.
        let mut turned: Vec<_> = edges.iter().rev().copied().collect();
        turned.rotate_left(1);
        turned[0].reverse();
        let rails = sheet.slide_rails(&turned, false, false).unwrap();
        let mut expected = xs.map(|x| rail(&sheet, [x, 0.0, 0.0], [x, -10.0, 0.0], None));
        expected.reverse();
        assert_eq!(rails, expected);
    }

    #[test]
    fn a_part_of_a_row_and_a_single_edge_slide_with_their_ends() {
        let sheet = sheet();
        // Two edges in the middle of the row y = 0: their three points, the ends along the edges
        // of the faces beside the selected edges.
        let rails = sheet.slide_rails(&row(&sheet, 0.0, &[-10.0, 0.0]), false, true).unwrap();
        assert_eq!(rails, [-10.0, 0.0, 10.0].map(|x| rail(&sheet, [x, 0.0, 0.0], [x, 10.0, 0.0], Some([x, -10.0, 0.0]))));
        let rails = sheet.slide_rails(&row(&sheet, 0.0, &[0.0]), true, true).unwrap();
        assert_eq!(rails, [10.0, 0.0].map(|x| rail(&sheet, [x, 0.0, 0.0], [x, -10.0, 0.0], Some([x, 10.0, 0.0]))));
    }

    #[test]
    fn a_rim_slides_inward_only_and_its_ends_along_the_rim() {
        let sheet = sheet();
        // The rim y = -20, read toward +X: its face lies toward +Y, and nothing lies behind.
        let rim = row(&sheet, -20.0, &[-20.0, -10.0, 0.0, 10.0]);
        let rails = sheet.slide_rails(&rim, false, true).unwrap();
        assert_eq!(rails, [-20.0, -10.0, 0.0, 10.0, 20.0].map(|x| rail(&sheet, [x, -20.0, 0.0], [x, -10.0, 0.0], None)));
        let [a, b] = rim[3];
        assert_eq!(
            refusal(&sheet, &rim, true),
            format!("subdivision: edge {b}-{a} has no face on that side: it is on the Form's open boundary; slide it the other way")
        );
        // A row that ends on the rim: its end points slide along the rim, with the rim behind them.
        let rails = sheet.slide_rails(&row(&sheet, 0.0, &[10.0]), false, true).unwrap();
        assert_eq!(rails[1], rail(&sheet, [20.0, 0.0, 0.0], [20.0, 10.0, 0.0], Some([20.0, -10.0, 0.0])));
    }

    #[test]
    fn a_closed_loop_slides_all_its_points_and_carries_no_end() {
        // A box of 40 mm with 2 by 2 faces a side: the loop z = 0 around it has 8 edges.
        let cage = crate::primitives::Parameters { segments: [2, 2, 2], ..Default::default() }.build().unwrap();
        let size = cage.points.iter().fold(0.0_f64, |size, point| size.max(point.z));
        let middle: Vec<_> = cage.edges().unwrap().into_iter().filter(|edge| edge.iter().all(|&id| cage.points[id].z == 0.0)).collect();
        assert_eq!(middle.len(), 8);
        let rails = cage.slide_rails(&middle, false, true).unwrap();
        assert_eq!(rails.len(), 8);
        // Every point goes straight up or straight down, all the same way, with the point on the other side behind it.
        let side = cage.points[rails[0].toward].z;
        assert!(side.abs() == size && size > 0.0);
        for rail in &rails {
            let [point, toward, behind] = [rail.point, rail.toward, rail.behind.unwrap()].map(|id| cage.points[id]);
            assert_eq!([toward.x, toward.y, toward.z], [point.x, point.y, side]);
            assert_eq!([behind.x, behind.y, behind.z], [point.x, point.y, -side]);
        }
        let back = cage.slide_rails(&middle, true, true).unwrap();
        assert!(back.iter().all(|rail| cage.points[rail.toward].z == -side));
        // The points in the order of the loop: each shares a cage edge with the next.
        let edges: BTreeSet<_> = middle.iter().map(|&[a, b]| key(a, b)).collect();
        assert!(rails.iter().zip(rails.iter().cycle().skip(1)).all(|(a, b)| edges.contains(&key(a.point, b.point))));
        // The loop around the top slides down the sides only. Behind the middle of a side lies the
        // middle of the top; behind a corner lie only the loop's own points, and none to curve through.
        let top: Vec<_> = cage.edges().unwrap().into_iter().filter(|edge| edge.iter().all(|&id| cage.points[id].z == size)).collect();
        let around: Vec<_> =
            top.iter().copied().filter(|edge| edge.iter().all(|&id| cage.points[id].x.abs().max(cage.points[id].y.abs()) == size)).collect();
        assert_eq!((top.len(), around.len()), (12, 8));
        let sides = [false, true].map(|back| cage.slide_rails(&around, back, true));
        let down = sides.iter().flatten().next().expect("one side slides");
        assert!(sides.iter().filter(|side| side.is_ok()).count() == 1 && down.len() == 8);
        let middle_of_top = at(&cage, [0.0, 0.0, size]);
        for rail in down {
            let point = cage.points[rail.point];
            let corner = point.x.abs() == size && point.y.abs() == size;
            assert_eq!(rail.behind, (!corner).then_some(middle_of_top), "{point:?}");
            assert_eq!(cage.points[rail.toward], Vec3::new(point.x, point.y, 0.0));
        }
    }

    #[test]
    fn points_with_no_single_edge_on_the_side_are_refused_by_name() {
        let sheet = sheet();
        let [a, b, c] = [[-10.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 10.0, 0.0]].map(|point| at(&sheet, point));
        // Along X and then up along Y: on the left the two edges are sides of one face, on the right
        // two edges lie between them.
        assert_eq!(
            refusal(&sheet, &[[a, b], [b, c]], false),
            format!("subdivision: point {b} has no edge to slide along on that side: the selected edges turn a corner of one face there")
        );
        assert_eq!(
            refusal(&sheet, &[[a, b], [b, c]], true),
            format!("subdivision: point {b} has more than one edge on that side; it needs exactly one to slide along")
        );
        // A box corner has three edges. A path through it along two of them has the third on one
        // side and none on the other.
        let cage = crate::primitives::Parameters { segments: [2, 2, 2], ..Default::default() }.build().unwrap();
        let size = cage.points.iter().fold(0.0_f64, |size, point| size.max(point.z));
        let [corner, along_x, along_y, along_z] =
            [[size, size, size], [0.0, size, size], [size, 0.0, size], [size, size, 0.0]].map(|point| at(&cage, point));
        let path = [[along_x, corner], [corner, along_y]];
        let sides = [false, true].map(|back| cage.slide_rails(&path, back, false));
        let (rails, refused): (Vec<_>, Vec<_>) = sides.into_iter().partition(|side| side.is_ok());
        let [Ok(rails)] = &rails[..] else { panic!("one side has the third edge") };
        assert_eq!(rails.iter().find(|rail| rail.point == corner).unwrap().toward, along_z);
        assert_eq!(
            refused[0].as_ref().unwrap_err().to_string(),
            format!("subdivision: point {corner} has no edge to slide along on that side: the selected edges turn a corner of one face there")
        );
    }

    #[test]
    fn creased_and_sharp_points_slide_straight() {
        let sheet = sheet();
        let edges = row(&sheet, 0.0, &[-20.0, -10.0, 0.0, 10.0]);
        let behind = |cage: &Cage| cage.slide_rails(&edges, false, true).unwrap().iter().map(|rail| rail.behind.is_some()).collect::<Vec<_>>();
        assert_eq!(behind(&sheet), [true; 5]);
        // A crease on the second selected edge: its two points slide straight.
        assert_eq!(behind(&sheet.with_creases(&edges[1..2], &[], 2.0).unwrap()), [true, false, false, true, true]);
        // A crease across the row, on an edge that is not selected, changes nothing; a sharp point does.
        let across = [[at(&sheet, [0.0, 0.0, 0.0]), at(&sheet, [0.0, 10.0, 0.0])]];
        assert_eq!(behind(&sheet.with_creases(&across, &[], 2.0).unwrap()), [true; 5]);
        assert_eq!(behind(&sheet.with_creases(&[], &[at(&sheet, [20.0, 0.0, 0.0])], 2.0).unwrap()), [true, true, true, true, false]);
    }

    #[test]
    fn a_point_with_two_edges_has_its_other_edge_on_both_sides_and_slides_straight() {
        // Two faces that share the edges 0-1 and 3-0: point 0 has no other edge. From 0 the way
        // on the side of the first face leads to 3, and so does the way on the other side.
        let points = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [20.0, 20.0]].map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec();
        let folded = Cage { points, faces: vec![vec![0, 1, 2, 3], vec![1, 0, 3, 4]], ..Default::default() };
        let rails = folded.slide_rails(&[[0, 1]], false, true).unwrap();
        assert_eq!(rails, [SlideRail { point: 0, toward: 3, behind: None }, SlideRail { point: 1, toward: 2, behind: Some(4) }]);
        assert!(slide_points(&folded.points, &rails, SlideAmount::Fraction(0.5)).is_ok_and(|slid| slid.is_ok()));
    }

    #[test]
    fn edges_that_are_no_path_are_refused() {
        let sheet = sheet();
        let edges = row(&sheet, 0.0, &[-20.0, -10.0, 0.0, 10.0]);
        let centre = at(&sheet, [0.0, 0.0, 0.0]);
        let up = [centre, at(&sheet, [0.0, 10.0, 0.0])];
        assert_eq!(refusal(&sheet, &[], false), "subdivision: select edges to slide");
        for bad in [
            vec![edges[0], edges[0]],
            vec![edges[0], [edges[0][1], edges[0][0]]],
            vec![[centre, centre]],
            vec![[centre, at(&sheet, [10.0, 10.0, 0.0])]],
            vec![[centre, 999]],
        ] {
            assert_eq!(refusal(&sheet, &bad, false), "subdivision: select distinct existing cage edges");
        }
        assert_eq!(
            refusal(&sheet, &[edges[1], edges[2], up], false),
            format!("subdivision: the selected edges branch at point {centre}; slide one path or one loop at a time")
        );
        let apart = "subdivision: the selected edges are not connected; slide one path or one loop at a time";
        assert_eq!(refusal(&sheet, &[edges[0], edges[2]], false), apart);
        assert_eq!(refusal(&sheet, &[edges[0], edges[3], edges[1]], false), apart);
        // The loop around the face from (0, 0) to (10, 10), anticlockwise, and an edge apart from it.
        let corners = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]].map(|corner| at(&sheet, corner));
        let around: Vec<_> = (0..4).map(|k| [corners[k], corners[(k + 1) % 4]]).collect();
        let far = row(&sheet, -20.0, &[-20.0]);
        assert_eq!(refusal(&sheet, &[around.clone(), far].concat(), false), apart);
        // The loop around one face: toward the face its points have no edge, away from it two.
        assert!(refusal(&sheet, &around, false).contains("has no edge to slide along on that side"));
        assert!(refusal(&sheet, &around, true).contains("has more than one edge on that side"));
    }

    #[test]
    fn the_kernel_places_the_points_of_the_rails() {
        let mut sheet = sheet();
        // The row y = 0 lifted to z = 1: with y = -10 and y = 10 at z = 0 it samples z = 1 - y²/100.
        let edges = row(&sheet, 0.0, &[-20.0, -10.0, 0.0, 10.0]);
        for point in &mut sheet.points {
            if point.y == 0.0 {
                point.z = 1.0;
            }
        }
        let centre = at(&sheet, [0.0, 0.0, 1.0]);
        let place = |curved: bool, amount: SlideAmount| {
            let rails = sheet.slide_rails(&edges, false, curved).unwrap();
            let moved = slide_points(&sheet.points, &rails, amount).unwrap().unwrap();
            assert_eq!(moved.len(), 5);
            moved.into_iter().find(|&(id, _)| id == centre).unwrap().1
        };
        // Half the way along the curve: y = 5 at z = 0.75; along the straight edge at z = 0.5.
        assert!(place(true, SlideAmount::Fraction(0.5)).dist(Vec3::new(0.0, 5.0, 0.75)) < 1e-12);
        assert!(place(false, SlideAmount::Fraction(0.5)).dist(Vec3::new(0.0, 5.0, 0.5)) < 1e-12);
        // Each edge is √101 mm long, 10.0499: 10.1 mm is too far, and the refusal has the length.
        let rails = sheet.slide_rails(&edges, false, true).unwrap();
        let far = slide_points(&sheet.points, &rails, SlideAmount::Distance(10.1)).unwrap().unwrap_err();
        assert!((far.shortest - 101.0_f64.sqrt()).abs() < 1e-12);
        assert!(slide_points(&sheet.points, &rails, SlideAmount::Distance(10.0)).is_ok_and(|slid| slid.is_ok()));
    }
}
