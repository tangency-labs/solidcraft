//! How the points pair and where they go is tested in cad-geom's `cage_merge`; here the creases,
//! the second cage, the maps and the refusals as the user reads them. Expected values are worked
//! out by hand.
use super::*;
use cad_values::Vec3;

fn p(x: f64, y: f64) -> Vec3 {
    Vec3::new(x, y, 0.0)
}
fn cage(points: Vec<Vec3>, faces: &[&[usize]]) -> Cage {
    Cage { points, faces: faces.iter().map(|face| face.to_vec()).collect(), ..Default::default() }
}
/// A unit square, counterclockwise from its corner at (`x`, 0).
fn square(x: f64) -> Cage {
    cage(vec![p(x, 0.0), p(x + 1.0, 0.0), p(x + 1.0, 1.0), p(x, 1.0)], &[&[0, 1, 2, 3]])
}
/// The squares at x = 0 and x = 2 in one cage: 0 1 2 3 and 4 5 6 7. The open edge 1-2 faces 7-4.
fn two_squares() -> Cage {
    let mut points = square(0.0).points;
    points.extend(square(2.0).points);
    cage(points, &[&[0, 1, 2, 3], &[4, 5, 6, 7]])
}
/// Two squares side by side from (`x`, 0): 0 1 2 below, 3 4 5 above. Its opening has six edges.
fn strip(x: f64) -> Cage {
    let points = vec![p(x, 0.0), p(x + 1.0, 0.0), p(x + 2.0, 0.0), p(x, 1.0), p(x + 1.0, 1.0), p(x + 2.0, 1.0)];
    cage(points, &[&[0, 1, 4, 3], &[1, 2, 5, 4]])
}
fn refusal(result: Result<Merged>) -> String {
    result.unwrap_err().to_string()
}

#[test]
fn a_merged_pair_keeps_the_sharper_crease_of_its_two_edges_and_points() {
    let mut source = two_squares();
    source.edge_creases = [([1, 2], 2.0), ([7, 4], 5.0), ([5, 6], 1.0)].map(|(edge, sharpness)| EdgeCrease { edge, sharpness }).to_vec();
    source.vertex_creases = [(4, 3.0), (2, 4.0), (7, 6.0)].map(|(vertex, sharpness)| VertexCrease { vertex, sharpness }).to_vec();
    let merged = source.merge_rims(None, &[[1, 2]], Some(&[[7, 4]]), Keep::Middle).unwrap();
    // 4 joins 1 and 7 joins 2; 5 and 6 move up to 4 and 5.
    assert_eq!(merged.map, BTreeMap::from([(0, 0), (1, 1), (2, 2), (3, 3), (4, 1), (5, 4), (6, 5), (7, 2)]));
    assert!(merged.other.is_empty());
    assert_eq!(merged.second, [[7, 4]]);
    assert_eq!((merged.pairs, merged.gap, merged.flipped), (2, 1.0, false));
    assert_eq!(merged.cage.points, [p(0.0, 0.0), p(1.5, 0.0), p(1.5, 1.0), p(0.0, 1.0), p(3.0, 0.0), p(3.0, 1.0)]);
    assert_eq!(merged.cage.faces, [vec![0, 1, 2, 3], vec![1, 4, 5, 2]]);
    // The merged edge had 2 on one side and 5 on the other; the edge 5-6 is now 4-5.
    let edges: Vec<_> = merged.cage.edge_creases.iter().map(|crease| (crease.edge, crease.sharpness)).collect();
    assert_eq!(edges, [([1, 2], 5.0), ([4, 5], 1.0)]);
    // Point 1 takes the 3 of point 4; point 2 had 4 and point 7 had 6.
    let vertices: Vec<_> = merged.cage.vertex_creases.iter().map(|crease| (crease.vertex, crease.sharpness)).collect();
    assert_eq!(vertices, [(1, 3.0), (2, 6.0)]);
}

#[test]
fn weld_gathers_creases_the_same_way() {
    // A box split around one face: the first edge of the seam and its first point are creased at
    // 2.5, and both parts have that edge and that point. The second part's creases are then set
    // to 4 on the edge and 1 on the point. Welded back, the edge keeps 4 and the point 2.5.
    let cage = crate::primitive("box", 2.0, 1).unwrap();
    let face = cage.faces[0].clone();
    let seam: Vec<[usize; 2]> = face.iter().copied().zip(face.iter().copied().cycle().skip(1)).take(4).map(|(a, b)| [a, b]).collect();
    let cage = cage.with_creases(&[seam[0]], &[seam[0][0]], 2.5).unwrap();
    let [first, mut second] = cage.split_seam(&seam).unwrap();
    assert_eq!((first.edge_creases.len(), first.vertex_creases.len()), (1, 1));
    assert_eq!((second.edge_creases.len(), second.vertex_creases.len()), (1, 1));
    second.edge_creases[0].sharpness = 4.0;
    second.vertex_creases[0].sharpness = 1.0;
    let edge = |cage: &Cage| {
        let opening = cage.boundary_loops().unwrap().remove(0);
        [opening[0], opening[1]]
    };
    let welded = first.weld_openings(&second, edge(&first), edge(&second)).unwrap();
    assert_eq!((welded.points.len(), welded.faces.len()), (8, 6));
    assert_eq!(welded.edge_creases.iter().map(|crease| crease.sharpness).collect::<Vec<_>>(), [4.0]);
    assert_eq!(welded.vertex_creases.iter().map(|crease| crease.sharpness).collect::<Vec<_>>(), [2.5]);
}

#[test]
fn another_cage_joins_at_its_nearest_stretch_and_keeps_this_cages_numbers() {
    let (left, mut right) = (square(0.0), square(2.0));
    right.edge_creases = vec![EdgeCrease { edge: [3, 0], sharpness: 2.5 }];
    let merged = left.merge_rims(Some(&right), &[[1, 2]], None, Keep::Middle).unwrap();
    // The right square's edge 3-0 lies 1 away from 1-2; its other edges are further.
    assert_eq!(merged.second, [[0, 3]]);
    assert_eq!(merged.map, BTreeMap::from([(0, 0), (1, 1), (2, 2), (3, 3)]));
    assert_eq!(merged.other, BTreeMap::from([(0, 1), (1, 4), (2, 5), (3, 2)]));
    assert_eq!((merged.pairs, merged.gap, merged.flipped), (2, 1.0, false));
    assert_eq!(merged.cage.points, [p(0.0, 0.0), p(1.5, 0.0), p(1.5, 1.0), p(0.0, 1.0), p(3.0, 0.0), p(3.0, 1.0)]);
    assert_eq!(merged.cage.faces, [vec![0, 1, 2, 3], vec![1, 4, 5, 2]]);
    assert_eq!(merged.cage.edge_creases, [EdgeCrease { edge: [1, 2], sharpness: 2.5 }]);
    // Naming the edge gives the same cage, and the kept side decides where the points go.
    let named = left.merge_rims(Some(&right), &[[1, 2]], Some(&[[3, 0]]), Keep::Middle).unwrap();
    assert_eq!(named.cage, merged.cage);
    assert_eq!(named.second, [[3, 0]]);
    let first = left.merge_rims(Some(&right), &[[1, 2]], None, Keep::First).unwrap();
    assert_eq!(first.cage.points[1..3], [p(1.0, 0.0), p(1.0, 1.0)]);
    let second = left.merge_rims(Some(&right), &[[1, 2]], None, Keep::Second).unwrap();
    assert_eq!(second.cage.points[1..3], [p(2.0, 0.0), p(2.0, 1.0)]);
    assert_eq!(first.cage.faces, second.cage.faces);
}

#[test]
fn a_cage_wound_the_other_way_is_turned_over() {
    let (left, mut right) = (square(0.0), square(2.0));
    right.faces = vec![vec![0, 3, 2, 1]];
    let merged = left.merge_rims(Some(&right), &[[1, 2]], None, Keep::Middle).unwrap();
    assert!(merged.flipped);
    // 0 3 2 1 reversed is 1 2 3 0; the right square's 0 1 2 3 are now 1 4 5 2.
    assert_eq!(merged.cage.faces, [vec![0, 1, 2, 3], vec![4, 5, 2, 1]]);
}

#[test]
fn refusals_say_what_to_change() {
    let both = two_squares();
    let (left, right) = (square(0.0), square(2.0));
    let whole = [[0, 1], [1, 2], [2, 3], [3, 0]];
    assert_eq!(
        refusal(both.merge_rims(None, &[[1, 2]], None, Keep::Middle)),
        "subdivision: select the edges of the second rim, or another Form to merge with"
    );
    assert_eq!(
        refusal(both.merge_rims(None, &[[1, 2]], Some(&[[7, 4], [4, 5]]), Keep::Middle)),
        "subdivision: the first rim has 1 edge and the second has 2 edges; the points are paired one to one, so both rims need the same number of \
         edges: insert an edge across the shorter rim, delete edges along the longer one, or bridge the two openings instead"
    );
    assert_eq!(
        refusal(both.merge_rims(None, &[[0, 2]], Some(&[[7, 4]]), Keep::Middle)),
        "subdivision: points 0 and 2 are not the two ends of an edge on an open rim; Merge Edge joins edges that have a face on one side only"
    );
    assert_eq!(
        refusal(left.merge_rims(Some(&right), &[[1, 2]], Some(&[[0, 2]]), Keep::Middle)),
        "subdivision: points 0 and 2 of the other Form are not the two ends of an edge on an open rim; Merge Edge joins edges that have a face on \
         one side only"
    );
    assert_eq!(
        refusal(both.merge_rims(None, &[[0, 1], [2, 3]], Some(&[[7, 4]]), Keep::Middle)),
        "subdivision: the edges of the first rim are not one run along one opening; select edges that follow one another"
    );
    assert_eq!(
        refusal(both.merge_rims(None, &[[1, 2], [2, 3]], Some(&[[2, 3], [3, 0]]), Keep::Middle)),
        "subdivision: the edge between points 2 and 3 is in both rims; an edge merges with another edge"
    );
    assert_eq!(
        refusal(both.merge_rims(None, &whole, Some(&[[4, 5], [5, 6], [6, 7]]), Keep::Middle)),
        "subdivision: the first rim is a whole opening and the second rim is a stretch with two ends; merge two whole openings or two stretches"
    );
    assert_eq!(
        refusal(both.merge_rims(None, &[[0, 1]], Some(&[[1, 2]]), Keep::Middle)),
        "subdivision: points 0 and 2 would become one point, but both are corners of one face, which would lose a side"
    );
    // With another cage the first rim is on this one: its square has the points 0 to 3 only.
    assert_eq!(
        refusal(left.merge_rims(Some(&right), &[[5, 6]], Some(&[[3, 0]]), Keep::Middle)),
        "subdivision: points 5 and 6 are not the two ends of an edge on an open rim; Merge Edge joins edges that have a face on one side only"
    );
    // Two single squares merged all round would be two faces on four points.
    assert_eq!(
        refusal(left.merge_rims(Some(&right), &whole, None, Keep::Middle)),
        "subdivision: two faces would end up with the same corners (points 0, 1, 2 and 3); keep at least one more row of faces between the two rims"
    );
}

#[test]
fn a_face_left_without_area_is_refused_in_words() {
    // The unit square at the origin and another one above it in y with a gap of 1: (0, 2),
    // (1, 2), (1, 3), (0, 3). This one's right edge 1-2 at x = 1 merges with the other's left
    // edge 3-0 at x = 0; 1 pairs with the other's 0 and 2 with its 3. On the other's rim, at
    // (0, 2) and (0, 3), this square would have all four corners on x = 0.
    let lower = square(0.0);
    let upper = cage(vec![p(0.0, 2.0), p(1.0, 2.0), p(1.0, 3.0), p(0.0, 3.0)], &[&[0, 1, 2, 3]]);
    assert_eq!(
        refusal(lower.merge_rims(Some(&upper), &[[1, 2]], Some(&[[3, 0]]), Keep::Second)),
        "subdivision: the face at points 0, 1, 2 and 3 would have no area, because its corners would lie on one line; put the merged points \
         somewhere else, or move one of them first"
    );
    // On this one's rim, at (1, 0) and (1, 1), the other square would lie on x = 1: its corners
    // 0 and 3 are this one's 1 and 2 by then.
    assert_eq!(
        refusal(lower.merge_rims(Some(&upper), &[[1, 2]], Some(&[[3, 0]]), Keep::First)),
        "subdivision: the face at points 1 and 2 and points 1 and 2 of the other Form would have no area, because its corners would lie on one \
         line; put the merged points somewhere else, or move one of them first"
    );
    // Halfway both squares are slanted: six points, two faces.
    let merged = lower.merge_rims(Some(&upper), &[[1, 2]], Some(&[[3, 0]]), Keep::Middle).unwrap();
    assert_eq!((merged.cage.points.len(), merged.cage.faces.len()), (6, 2));
    assert_eq!(merged.cage.points[1..3], [p(0.5, 1.0), p(0.5, 2.0)]);
}

#[test]
fn a_search_on_the_other_cage_says_what_it_found() {
    let left = square(0.0);
    let whole = [[0, 1], [1, 2], [2, 3], [3, 0]];
    assert_eq!(
        refusal(left.merge_rims(Some(&strip(2.0)), &whole, None, Keep::Middle)),
        "subdivision: the selected opening has 4 edges, and the other Form has no opening with as many (its openings have 6); the points are \
         paired one to one: insert or delete edges until both have the same number, or bridge the two openings instead"
    );
    // Five of the strip's six edges have six points; the square's opening has four.
    let stretch = [[0, 1], [1, 2], [2, 5], [5, 4], [4, 3]];
    assert_eq!(
        refusal(strip(0.0).merge_rims(Some(&square(3.0)), &stretch, None, Keep::Middle)),
        "subdivision: the selected stretch has 5 edges with two ends and needs an opening of at least 6 edges; the other Form's openings have 4"
    );
    let closed = crate::primitive("box", 10.0, 1).unwrap();
    assert_eq!(refusal(left.merge_rims(Some(&closed), &[[1, 2]], None, Keep::Middle)), "subdivision: the other Form has no open rim");
}

#[test]
fn selected_edges_split_into_the_runs_of_each_opening() {
    let both = two_squares();
    // 0-2 is a diagonal and 9 is no point; 4-7 and 5-4 follow one another across the start of
    // their opening's list of points.
    let runs = both.rim_runs(&[[2, 1], [4, 7], [5, 4], [0, 2], [9, 9]]).unwrap();
    assert_eq!(runs, [vec![[2, 1]], vec![[4, 7], [5, 4]]]);
    let whole = both.rim_runs(&[[3, 0], [2, 3], [0, 1], [1, 2]]).unwrap();
    assert_eq!(whole, [vec![[0, 1], [1, 2], [2, 3], [3, 0]]]);
    // Two stretches of one opening are two runs.
    let apart = both.rim_runs(&[[0, 1], [2, 3]]).unwrap();
    assert_eq!(apart, [vec![[0, 1]], vec![[2, 3]]]);
    assert!(both.rim_runs(&[]).unwrap().is_empty());
}

#[test]
fn a_straight_rim_folded_onto_its_middle_point_is_refused_and_a_bent_one_still_evaluates() {
    // The lower edges 0-1 and 1-2 of the strip share point 1. Merged, 0 and 2 meet halfway at
    // (1, 0), which is where point 1 lies: the edge 0-1 would have no length.
    assert_eq!(
        refusal(strip(0.0).merge_rims(None, &[[0, 1]], Some(&[[1, 2]]), Keep::Middle)),
        "subdivision: points 0 and 1 would lie at the same place, and the edge between them would have no length; move one of them first, or put \
         the merged points somewhere else"
    );
    // With point 1 lowered by 1 the place is free: 2 goes and 3, 4, 5 become 2, 3, 4. Both faces
    // now share the edges 0-1 and 1-3, and point 1 has those two edges only. Such a cage is
    // valid, and the surface is evaluated as for any other.
    let mut bent = strip(0.0);
    bent.points[1] = Vec3::new(1.0, 0.0, -1.0);
    let merged = bent.merge_rims(None, &[[0, 1]], Some(&[[1, 2]]), Keep::Middle).unwrap();
    assert_eq!(merged.cage.faces, [vec![0, 1, 3, 2], vec![1, 0, 4, 3]]);
    assert_eq!(merged.cage.points, [p(1.0, 0.0), Vec3::new(1.0, 0.0, -1.0), p(0.0, 1.0), p(1.0, 1.0), p(2.0, 1.0)]);
    assert_eq!((merged.pairs, merged.gap), (1, 2.0));
    assert!(merged.cage.mesh(2).is_ok());
}

#[test]
fn only_a_run_around_an_inner_corner_has_halves_that_zip() {
    // Three squares of a 2 x 2 grid, the upper right one missing: 0 1 2 along y = 0, 3 4 5 along
    // y = 1 and 6 7 along y = 2. The rim runs 0 1 2 5 4 7 6 3, and point 4, the tip of the notch,
    // has all three faces around it.
    let grid: Vec<Vec3> = (0..8).map(|i| p(f64::from(i % 3), f64::from(i / 3))).collect();
    let notched = cage(grid, &[&[0, 1, 4, 3], &[1, 2, 5, 4], &[3, 4, 7, 6]]);
    let run = notched.rim_runs(&[[4, 7], [5, 4]]).unwrap().remove(0);
    assert_eq!(run, [[5, 4], [4, 7]]);
    assert_eq!(notched.zip_halves(&run), Some([&[[5, 4]][..], &[[4, 7]][..]]));
    // Two more edges, one on each side, still fold at point 4.
    let wider = [[2, 5], [5, 4], [4, 7], [7, 6]];
    assert_eq!(notched.zip_halves(&wider), Some([&wider[..2], &wider[2..]]));
    // Point 1 on the outline has two faces: the edges 0-1 and 1-2 are one straight rim.
    assert_eq!(notched.zip_halves(&[[0, 1], [1, 2]]), None);
    // An odd number of edges has no middle point, and neither has a whole opening.
    assert_eq!(notched.zip_halves(&[[5, 4]]), None);
    assert_eq!(notched.zip_halves(&[[2, 5], [5, 4], [4, 7]]), None);
    assert_eq!(square(0.0).zip_halves(&[[0, 1], [1, 2], [2, 3], [3, 0]]), None);
}
