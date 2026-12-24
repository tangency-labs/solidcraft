//! Expected controls, faces and counts are worked out by hand in each test.
use super::*;

fn p(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn cage<'a>(points: &'a [Vec3], faces: &'a [Vec<usize>]) -> Cage<'a> {
    Cage { points, faces }
}

/// Two unit squares in the plane z = 0 with a gap of 1 between them: 0 1 2 3 on the left and
/// 4 5 6 7 on the right, both counterclockwise seen from above. The open edge 1→2 faces 7→4.
fn two_squares() -> (Vec<Vec3>, Vec<Vec<usize>>) {
    let points = vec![
        p(0.0, 0.0, 0.0),
        p(1.0, 0.0, 0.0),
        p(1.0, 1.0, 0.0),
        p(0.0, 1.0, 0.0),
        p(2.0, 0.0, 0.0),
        p(3.0, 0.0, 0.0),
        p(3.0, 1.0, 0.0),
        p(2.0, 1.0, 0.0),
    ];
    (points, vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]])
}

/// Two square tubes of four faces, one above the other with a gap of 1. The lower one has the
/// ring 0 1 2 3 at z = 0 and 4 5 6 7 at z = 1. The upper one has 8 9 10 11 at z = 2 and
/// 12 13 14 15 at z = 3, and starts one corner further round: 8 lies above 5.
fn two_tubes() -> (Vec<Vec3>, Vec<Vec<usize>>) {
    let ring = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut points = Vec::new();
    for z in [0.0, 1.0] {
        points.extend(ring.iter().map(|&[x, y]| p(x, y, z)));
    }
    for z in [2.0, 3.0] {
        points.extend((1..5).map(|i| p(ring[i % 4][0], ring[i % 4][1], z)));
    }
    let faces = vec![
        vec![0, 1, 5, 4],
        vec![1, 2, 6, 5],
        vec![2, 3, 7, 6],
        vec![3, 0, 4, 7],
        vec![8, 9, 13, 12],
        vec![9, 10, 14, 13],
        vec![10, 11, 15, 14],
        vec![11, 8, 12, 15],
    ];
    (points, faces)
}

const LOWER_TOP: [[usize; 2]; 4] = [[4, 5], [5, 6], [6, 7], [7, 4]];
const UPPER_BOTTOM: [[usize; 2]; 4] = [[8, 9], [9, 10], [10, 11], [11, 8]];

#[test]
fn two_facing_edges_of_separate_squares_meet_halfway() {
    let (points, faces) = two_squares();
    let merged = merged(cage(&points, &faces), &[[1, 2]], &[[7, 4]], Keep::Middle).unwrap();
    // 1 pairs with 4 and 2 with 7, a distance of 1 each; the other way round is a diagonal.
    assert_eq!(merged.pairs, [[1, 4], [2, 7]]);
    assert_eq!(merged.gap, 1.0);
    assert!(!merged.flipped);
    // 4 and 7 are gone, 5 and 6 move up to 4 and 5.
    assert_eq!(merged.map, [0, 1, 2, 3, 1, 4, 5, 2]);
    assert_eq!(merged.faces, [vec![0, 1, 2, 3], vec![1, 4, 5, 2]]);
    let expected = [
        p(0.0, 0.0, 0.0),
        p(1.5, 0.0, 0.0),
        p(1.5, 1.0, 0.0),
        p(0.0, 1.0, 0.0),
        p(3.0, 0.0, 0.0),
        p(3.0, 1.0, 0.0),
    ];
    assert_eq!(merged.points, expected);
}

#[test]
fn the_merged_controls_stay_on_the_rim_that_is_kept() {
    let (points, faces) = two_squares();
    let first = merged(cage(&points, &faces), &[[2, 1]], &[[4, 7]], Keep::First).unwrap();
    assert_eq!(first.points[1], p(1.0, 0.0, 0.0));
    assert_eq!(first.points[2], p(1.0, 1.0, 0.0));
    let second = merged(cage(&points, &faces), &[[2, 1]], &[[4, 7]], Keep::Second).unwrap();
    assert_eq!(second.points[1], p(2.0, 0.0, 0.0));
    assert_eq!(second.points[2], p(2.0, 1.0, 0.0));
    // Only the places differ.
    assert_eq!(first.faces, second.faces);
    assert_eq!(first.map, second.map);
    assert_eq!(first.points.len(), 6);
}

#[test]
fn a_piece_wound_the_other_way_is_turned_over() {
    let (points, mut faces) = two_squares();
    // Clockwise seen from above: its open edge now runs 4→7, the same way as 1→2.
    faces[1] = vec![4, 7, 6, 5];
    let merged = merged(cage(&points, &faces), &[[1, 2]], &[[7, 4]], Keep::Middle).unwrap();
    assert!(merged.flipped);
    assert_eq!(merged.pairs, [[1, 4], [2, 7]]);
    // 4 7 6 5 reversed is 5 6 7 4, and 4 5 6 7 are now 1 4 5 2: the two faces run along the
    // edge 1-2 in opposite directions.
    assert_eq!(merged.faces, [vec![0, 1, 2, 3], vec![4, 5, 2, 1]]);
}

#[test]
fn two_openings_pair_by_the_nearest_rotation() {
    let (points, faces) = two_tubes();
    let merged = merged(
        cage(&points, &faces),
        &LOWER_TOP,
        &UPPER_BOTTOM,
        Keep::Middle,
    )
    .unwrap();
    // The lower tube's upper opening runs 4→7→6→5; each control pairs with the one 1 above it.
    assert_eq!(merged.pairs, [[4, 11], [7, 10], [6, 9], [5, 8]]);
    assert_eq!(merged.gap, 1.0);
    assert!(!merged.flipped);
    // 16 controls less the 4 dropped; 12..15 move up to 8..11.
    assert_eq!(merged.points.len(), 12);
    assert_eq!(
        merged.map,
        [0, 1, 2, 3, 4, 5, 6, 7, 5, 6, 7, 4, 8, 9, 10, 11]
    );
    assert_eq!(merged.faces.len(), 8);
    assert_eq!(merged.faces[..4], faces[..4]);
    let upper = [
        vec![5, 6, 9, 8],
        vec![6, 7, 10, 9],
        vec![7, 4, 11, 10],
        vec![4, 5, 8, 11],
    ];
    assert_eq!(merged.faces[4..], upper);
    // The ring in the middle lies halfway, the rest stays.
    let ring = [
        p(0.0, 0.0, 1.5),
        p(1.0, 0.0, 1.5),
        p(1.0, 1.0, 1.5),
        p(0.0, 1.0, 1.5),
    ];
    assert_eq!(merged.points[4..8], ring);
    assert_eq!(merged.points[..4], points[..4]);
    assert_eq!(merged.points[8..], points[12..]);
    // One tube of three rings. Its 8 faces have 32 sides; the 4 around the lowest ring and the 4
    // around the highest stay open, every other side has its opposite.
    let sides: BTreeSet<(usize, usize)> = merged
        .faces
        .iter()
        .flat_map(|face| (0..4).map(|i| (face[i], face[(i + 1) % 4])))
        .collect();
    assert_eq!(sides.len(), 32);
    let open = sides.iter().filter(|&&(a, b)| !sides.contains(&(b, a)));
    assert_eq!(open.count(), 8);
}

#[test]
fn two_stretches_of_one_opening_close_like_a_zip() {
    // Three squares of a 2 x 2 grid, the upper right one missing; control 8 is unused.
    let mut points = Vec::new();
    for y in [0.0, 1.0, 2.0] {
        points.extend([0.0, 1.0, 2.0].map(|x| p(x, y, 0.0)));
    }
    let faces = vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4], vec![3, 4, 7, 6]];
    // The notch runs 5→4→7. Its two edges share 4, so only 5 and 7 are a pair.
    let merged = merged(cage(&points, &faces), &[[4, 5]], &[[4, 7]], Keep::Middle).unwrap();
    assert_eq!(merged.pairs, [[5, 7]]);
    assert_eq!(merged.gap, 2.0_f64.sqrt());
    assert!(!merged.flipped);
    assert_eq!(merged.map, [0, 1, 2, 3, 4, 5, 6, 5, 7]);
    assert_eq!(
        merged.faces,
        [vec![0, 1, 4, 3], vec![1, 2, 5, 4], vec![3, 4, 5, 6]]
    );
    assert_eq!(merged.points.len(), 8);
    assert_eq!(merged.points[5], p(1.5, 1.5, 0.0));
    assert_eq!(merged.points[7], p(2.0, 2.0, 0.0));
}

#[test]
fn rims_that_cannot_be_merged_are_refused_by_name() {
    let (points, faces) = two_squares();
    let squares = cage(&points, &faces);
    let refused = |first: &[[usize; 2]], second: &[[usize; 2]]| {
        merged(squares, first, second, Keep::Middle).unwrap_err()
    };
    assert_eq!(refused(&[], &[[7, 4]]), Unmerged::Empty { first: true });
    assert_eq!(refused(&[[1, 2]], &[]), Unmerged::Empty { first: false });
    // 0-2 is a diagonal and 8 is no control.
    assert_eq!(
        refused(&[[0, 2]], &[[7, 4]]),
        Unmerged::NotOpen { edge: [0, 2] }
    );
    assert_eq!(
        refused(&[[1, 2]], &[[7, 8]]),
        Unmerged::NotOpen { edge: [7, 8] }
    );
    // 0→1 and 2→3 are opposite sides of the left square.
    assert_eq!(
        refused(&[[0, 1], [2, 3]], &[[7, 4]]),
        Unmerged::Apart { first: true }
    );
    assert_eq!(
        refused(&[[1, 2]], &[[4, 5], [6, 7]]),
        Unmerged::Apart { first: false }
    );
    assert_eq!(
        refused(&[[1, 2], [2, 3]], &[[2, 3], [3, 0]]),
        Unmerged::Shared { edge: [2, 3] }
    );
    assert_eq!(
        refused(&[[1, 2]], &[[7, 4], [4, 5]]),
        Unmerged::Uneven {
            first: 1,
            second: 2
        }
    );
    // All four edges of the left square are a whole opening, three of the right one are not.
    assert_eq!(
        refused(&[[0, 1], [1, 2], [2, 3], [3, 0]], &[[4, 5], [5, 6], [6, 7]]),
        Unmerged::Ends { first_closed: true }
    );
    // 0 and 2 would become one, and both are corners of the left square.
    assert_eq!(
        refused(&[[0, 1]], &[[1, 2]]),
        Unmerged::Collapsed { points: [0, 2] }
    );
}

#[test]
fn a_whole_opening_spread_over_two_is_apart() {
    let (points, faces) = two_tubes();
    let mut both: Vec<[usize; 2]> = LOWER_TOP.to_vec();
    both.extend(UPPER_BOTTOM);
    let lower_bottom = [[0, 1], [1, 2], [2, 3], [3, 0]];
    assert_eq!(
        merged(cage(&points, &faces), &both, &lower_bottom, Keep::Middle),
        Err(Unmerged::Apart { first: true })
    );
}

#[test]
fn a_merge_that_would_break_the_surface_is_refused() {
    // Four triangles around control 0, open between 5 and 1. Merging 1→2 with 4→5 pairs 2 with
    // 4, so the triangles 0 1 2 and 0 3 4 would both run along the edge from 2 to 0.
    let fan = [
        p(0.0, 0.0, 0.0),
        p(1.0, 0.0, 0.0),
        p(1.0, 1.0, 0.0),
        p(0.0, 1.0, 0.0),
        p(-1.0, 1.0, 0.0),
        p(-1.0, 0.0, 0.0),
    ];
    let triangles = vec![vec![0, 1, 2], vec![0, 2, 3], vec![0, 3, 4], vec![0, 4, 5]];
    assert_eq!(
        merged(cage(&fan, &triangles), &[[1, 2]], &[[4, 5]], Keep::Middle),
        Err(Unmerged::Overlapping { edge: [0, 2] })
    );
    // Two squares side by side, rolled up until their far edges meet, would be two faces on the
    // same four controls.
    let strip = [
        p(0.0, 0.0, 0.0),
        p(1.0, 0.0, 0.0),
        p(2.0, 0.0, 0.0),
        p(0.0, 1.0, 0.0),
        p(1.0, 1.0, 0.0),
        p(2.0, 1.0, 0.0),
    ];
    let squares = vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4]];
    assert_eq!(
        merged(cage(&strip, &squares), &[[3, 0]], &[[2, 5]], Keep::Middle),
        Err(Unmerged::Doubled {
            corners: vec![0, 1, 3, 4]
        })
    );
}

#[test]
fn a_merged_control_that_lands_on_its_neighbour_is_refused() {
    // Two squares side by side: 0 1 2 along y = 0, 3 4 5 along y = 1. The lower edges 0→1 and
    // 1→2 share control 1, so 0 and 2 are the one pair. Halfway between (0, 0) and (2, 0) is
    // (1, 0), where control 1 lies: the edge 0-1 would have no length.
    let flat = [
        p(0.0, 0.0, 0.0),
        p(1.0, 0.0, 0.0),
        p(2.0, 0.0, 0.0),
        p(0.0, 1.0, 0.0),
        p(1.0, 1.0, 0.0),
        p(2.0, 1.0, 0.0),
    ];
    let squares = vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4]];
    let strip = cage(&flat, &squares);
    assert_eq!(
        merged(strip, &[[0, 1]], &[[1, 2]], Keep::Middle),
        Err(Unmerged::NoLength { edge: [0, 1] })
    );
    // Kept on the first rim the pair lies at (0, 0), 1 away from control 1. Control 2 goes and
    // 3 4 5 move up; both faces now share the edges 0-1 and 1-3.
    let kept = merged(strip, &[[0, 1]], &[[1, 2]], Keep::First).unwrap();
    assert_eq!(kept.pairs, [[0, 2]]);
    assert_eq!(kept.map, [0, 1, 0, 2, 3, 4]);
    assert_eq!(kept.faces, [vec![0, 1, 3, 2], vec![1, 0, 4, 3]]);
    assert_eq!(kept.points[..2], [p(0.0, 0.0, 0.0), p(1.0, 0.0, 0.0)]);
    // With control 1 lowered by 1 the halfway place is free.
    let mut bent = flat;
    bent[1] = p(1.0, 0.0, -1.0);
    let halfway = merged(cage(&bent, &squares), &[[0, 1]], &[[1, 2]], Keep::Middle).unwrap();
    assert_eq!(halfway.points[..2], [p(1.0, 0.0, 0.0), p(1.0, 0.0, -1.0)]);
    assert_eq!(halfway.gap, 2.0);
}

/// Two unit squares in the plane z = 0, one above the other in y with a gap of 1: 0 1 2 3 below
/// and 4 5 6 7 above, both counterclockwise seen from above. The lower one's right edge 1→2 at
/// x = 1 and the upper one's left edge 7→4 at x = 0 are open. 1 pairs with 4 and 2 with 7: from
/// (1, 0) to (0, 2) and from (1, 1) to (0, 3), a squared distance of 1 + 4 each. The other way
/// round, 1 with 7 and 2 with 4, is 1 + 9 and 1 + 1.
fn two_squares_askew() -> (Vec<Vec3>, Vec<Vec<usize>>) {
    let points = vec![
        p(0.0, 0.0, 0.0),
        p(1.0, 0.0, 0.0),
        p(1.0, 1.0, 0.0),
        p(0.0, 1.0, 0.0),
        p(0.0, 2.0, 0.0),
        p(1.0, 2.0, 0.0),
        p(1.0, 3.0, 0.0),
        p(0.0, 3.0, 0.0),
    ];
    (points, vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]])
}

#[test]
fn a_face_whose_corners_would_lie_on_one_line_is_refused() {
    let (points, faces) = two_squares_askew();
    let squares = cage(&points, &faces);
    // On the second rim the pairs lie at (0, 2) and (0, 3): the lower square would have its
    // corners at (0, 0), (0, 2), (0, 3) and (0, 1), all on x = 0, with four sides of length.
    assert_eq!(
        merged(squares, &[[1, 2]], &[[7, 4]], Keep::Second),
        Err(Unmerged::NoArea {
            corners: vec![0, 1, 2, 3]
        })
    );
    // On the first rim they lie at (1, 0) and (1, 1): the upper square would be on x = 1. Its
    // corners 4 and 7 go by their partners 1 and 2.
    assert_eq!(
        merged(squares, &[[1, 2]], &[[7, 4]], Keep::First),
        Err(Unmerged::NoArea {
            corners: vec![1, 5, 6, 2]
        })
    );
    // Halfway, at (0.5, 1) and (0.5, 2), both faces are slanted and keep their area.
    let halfway = merged(squares, &[[1, 2]], &[[7, 4]], Keep::Middle).unwrap();
    assert_eq!(halfway.pairs, [[1, 4], [2, 7]]);
    assert_eq!(halfway.gap, 5.0_f64.sqrt());
    assert_eq!(halfway.points.len(), 6);
    assert_eq!(halfway.points[1..3], [p(0.5, 1.0, 0.0), p(0.5, 2.0, 0.0)]);
    // A face that was flat before and has no merged corner is not the merge's business: a third
    // piece 8 9 10 11 along y = 5 leaves the merge halfway as it was. 4 and 7 go, and the
    // controls after them move up by one and by two.
    let (mut points, mut faces) = two_squares_askew();
    points.extend((0..4).map(|i| p(f64::from(i), 5.0, 0.0)));
    faces.push(vec![8, 9, 10, 11]);
    let beside = merged(cage(&points, &faces), &[[1, 2]], &[[7, 4]], Keep::Middle).unwrap();
    assert_eq!(beside.map, [0, 1, 2, 3, 1, 4, 5, 2, 6, 7, 8, 9]);
    assert_eq!(beside.faces[2], [6, 7, 8, 9]);
    // Nor is a face that was flat before and stays so. The lower square already has its corners
    // at (0, 0), (0, 2), (0, 3) and (0, 1), with 1 and 2 where 4 and 7 of the upper square are:
    // the pairs close a gap of 0 and nothing moves.
    let (mut points, faces) = two_squares_askew();
    points[1] = p(0.0, 2.0, 0.0);
    points[2] = p(0.0, 3.0, 0.0);
    points[3] = p(0.0, 1.0, 0.0);
    let already = merged(cage(&points, &faces), &[[1, 2]], &[[7, 4]], Keep::Middle).unwrap();
    assert_eq!(already.gap, 0.0);
    assert_eq!(already.faces, [vec![0, 1, 2, 3], vec![1, 4, 5, 2]]);
    assert_eq!(already.points[..4], points[..4]);
}

#[test]
fn a_face_counts_as_flat_below_a_billionth_of_the_square_on_its_longest_side() {
    // As above on the second rim, with corner 3 moved off the line x = 0 by `off`. The lower
    // square becomes (0, 0), (0, 2), (0, 3), (off, 1): the triangle (0, 0), (0, 3), (off, 1) of
    // area 1.5 off, with a longest side of 2. It has no area up to 1.5 off = 4e-9.
    let (mut points, faces) = two_squares_askew();
    points[3] = p(1e-9, 1.0, 0.0);
    assert_eq!(
        merged(cage(&points, &faces), &[[1, 2]], &[[7, 4]], Keep::Second),
        Err(Unmerged::NoArea {
            corners: vec![0, 1, 2, 3]
        })
    );
    points[3] = p(1e-8, 1.0, 0.0);
    let thin = merged(cage(&points, &faces), &[[1, 2]], &[[7, 4]], Keep::Second).unwrap();
    assert_eq!(thin.faces[0], [0, 1, 2, 3]);
    assert_eq!(
        thin.points[..4],
        [
            p(0.0, 0.0, 0.0),
            p(0.0, 2.0, 0.0),
            p(0.0, 3.0, 0.0),
            p(1e-8, 1.0, 0.0)
        ]
    );
}

#[test]
fn an_exact_tie_goes_to_the_pairing_that_turns_nothing_over() {
    // Two quads that are mirror images about x = 0, both counterclockwise seen from above. The
    // open edge 3→0 runs from (2, 1) to (1, 0), its image 4→5 from (-1, 0) to (-2, 1). Each
    // control with its image: 4² + 2² = 20. Crosswise, 3 with 4 and 0 with 5: (3² + 1²) twice,
    // 20 as well, and the second quad would be turned over.
    let points = [
        p(1.0, 0.0, 0.0),
        p(3.0, 0.0, 0.0),
        p(3.0, 1.0, 0.0),
        p(2.0, 1.0, 0.0),
        p(-1.0, 0.0, 0.0),
        p(-2.0, 1.0, 0.0),
        p(-3.0, 1.0, 0.0),
        p(-3.0, 0.0, 0.0),
    ];
    let faces = vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]];
    let merged = merged(cage(&points, &faces), &[[3, 0]], &[[4, 5]], Keep::Middle).unwrap();
    assert!(!merged.flipped);
    assert_eq!(merged.pairs, [[3, 5], [0, 4]]);
    assert_eq!(merged.gap, 4.0);
    // 4 and 5 are gone, 6 and 7 move up; the merged controls lie on the mirror plane.
    assert_eq!(merged.map, [0, 1, 2, 3, 0, 3, 4, 5]);
    assert_eq!(merged.faces, [vec![0, 1, 2, 3], vec![0, 3, 4, 5]]);
    assert_eq!(merged.points[0], p(0.0, 0.0, 0.0));
    assert_eq!(merged.points[3], p(0.0, 1.0, 0.0));
}

#[test]
fn edges_sort_into_the_runs_they_make() {
    let (points, faces) = two_squares();
    let squares = cage(&points, &faces);
    // 2-1 is the open edge 1→2 given backwards. 4-7 and 5-4 follow one another, 7→4→5, across
    // the lowest control of their opening. 0-2 is a diagonal, 9 is no control, and 1-2 is given
    // a second time.
    let given = [[2, 1], [4, 7], [5, 4], [0, 2], [9, 9], [1, 2]];
    assert_eq!(
        runs(squares, &given),
        Ok(vec![vec![[2, 1]], vec![[4, 7], [5, 4]]])
    );
    // The run with the edge given first comes first.
    assert_eq!(
        runs(squares, &[[5, 4], [2, 1], [4, 7]]),
        Ok(vec![vec![[4, 7], [5, 4]], vec![[2, 1]]])
    );
    // A whole opening starts at its lowest control; two stretches of one opening are two runs.
    assert_eq!(
        runs(squares, &[[3, 0], [2, 3], [0, 1], [1, 2]]),
        Ok(vec![vec![[0, 1], [1, 2], [2, 3], [3, 0]]])
    );
    assert_eq!(
        runs(squares, &[[2, 3], [0, 1]]),
        Ok(vec![vec![[2, 3]], vec![[0, 1]]])
    );
    assert_eq!(runs(squares, &[]), Ok(vec![]));
    // Faces that are no surface have no rims.
    let twice = vec![vec![0, 1, 2, 3], vec![0, 1, 2]];
    assert_eq!(
        runs(cage(&points, &twice), &[[2, 3]]),
        Err(Unmerged::Layout)
    );
}

#[test]
fn faces_that_are_no_surface_are_refused() {
    let (mut points, mut faces) = two_squares();
    let refused = |points: &[Vec3], faces: &[Vec<usize>]| {
        merged(cage(points, faces), &[[1, 2]], &[[7, 4]], Keep::Middle)
    };
    // A corner that is no control, a face of two corners, and a corner named twice in a row.
    for bad in [vec![0, 1, 9], vec![0, 1], vec![5, 5, 6]] {
        faces.push(bad);
        assert_eq!(refused(&points, &faces), Err(Unmerged::Layout));
        faces.pop();
    }
    // A second face along 1→2 in the same direction.
    faces.push(vec![1, 2, 6]);
    assert_eq!(refused(&points, &faces), Err(Unmerged::Layout));
    faces.pop();
    // A triangle that touches the left square at control 2 only: two openings meet there.
    faces.push(vec![2, 6, 5]);
    assert_eq!(refused(&points, &faces), Err(Unmerged::Layout));
    faces.pop();
    // Two closed fans that share their tip, control 8, and nothing else: the faces around it are
    // two fans. The squares merge; the tip is found afterwards.
    points.push(p(5.0, 0.0, 0.0));
    points.extend([p(6.0, 0.0, 0.0), p(6.0, 1.0, 0.0), p(6.0, 0.0, 1.0)]);
    points.extend([p(4.0, 0.0, 0.0), p(4.0, 1.0, 0.0), p(4.0, 0.0, 1.0)]);
    for ring in [[9, 10, 11], [12, 13, 14]] {
        for i in 0..3 {
            faces.push(vec![8, ring[i], ring[(i + 1) % 3]]);
        }
    }
    assert_eq!(
        refused(&points, &faces),
        Err(Unmerged::Pinched { point: 8 })
    );
    // A control that is no finite point.
    let (mut points, faces) = two_squares();
    points[4].x = f64::NAN;
    assert_eq!(refused(&points, &faces), Err(Unmerged::Layout));
}

#[test]
fn a_rim_longer_than_the_limit_is_refused() {
    // A strip of MAX_RIM + 1 squares: 0..=n below, n + 1..=2n + 1 above.
    let n = MAX_RIM + 1;
    let mut points: Vec<Vec3> = (0..=n).map(|i| p(i as f64, 0.0, 0.0)).collect();
    points.extend((0..=n).map(|i| p(i as f64, 1.0, 0.0)));
    let faces: Vec<Vec<usize>> = (0..n)
        .map(|i| vec![i, i + 1, i + n + 2, i + n + 1])
        .collect();
    let below: Vec<[usize; 2]> = (0..n).map(|i| [i, i + 1]).collect();
    let above: Vec<[usize; 2]> = (0..n).map(|i| [i + n + 1, i + n + 2]).collect();
    let strip = cage(&points, &faces);
    assert_eq!(
        merged(strip, &below, &above[..1], Keep::Middle),
        Err(Unmerged::TooLong { first: true })
    );
    assert_eq!(
        merged(strip, &below[..1], &above, Keep::Middle),
        Err(Unmerged::TooLong { first: false })
    );
    // One edge less is within the limit. Each control then pairs with the one above it, and
    // the first such two, 1 and n + 2, are corners of the first square.
    assert_eq!(
        merged(strip, &below[1..], &above[1..], Keep::Middle),
        Err(Unmerged::Collapsed { points: [1, n + 2] })
    );
}

#[test]
fn the_nearest_stretch_is_found_on_the_other_piece() {
    // The left square of `two_squares`, and to its right a column of two squares: 4 5 6 7 below
    // and 7 6 8 9 above. Its opening runs 4→5→6→8→9→7→4.
    let (mut points, mut faces) = two_squares();
    points.extend([p(3.0, 2.0, 0.0), p(2.0, 2.0, 0.0)]);
    faces.push(vec![7, 6, 8, 9]);
    let column = cage(&points, &faces);
    // 7→4 faces 1→2 at a distance of 1; 9→7 lies one square higher.
    assert_eq!(nearest(column, &[[1, 2]], 4), Ok(vec![[4, 7]]));
    // Of the two edges on its left, the upper one is nearer to an edge moved up by 1.
    points[1].y = 1.0;
    points[2].y = 2.0;
    assert_eq!(
        nearest(cage(&points, &faces), &[[1, 2]], 4),
        Ok(vec![[7, 9]])
    );
    // A stretch of two edges: 9→7→4 lies nearest the left square's 0→1→2 moved to x = 1.
    points[0] = p(1.0, 0.0, 0.0);
    points[1] = p(1.0, 1.0, 0.0);
    points[2] = p(1.0, 2.0, 0.0);
    points[3] = p(0.0, 1.0, 0.0);
    assert_eq!(
        nearest(cage(&points, &faces), &[[0, 1], [1, 2]], 4),
        Ok(vec![[4, 7], [7, 9]])
    );
}

#[test]
fn the_nearest_opening_is_found_for_a_whole_opening() {
    let (points, faces) = two_tubes();
    let tubes = cage(&points, &faces);
    // The upper tube's lower opening lies 1 above, its upper one 2.
    let found = nearest(tubes, &LOWER_TOP, 8).unwrap();
    assert_eq!(found, [[11, 10], [10, 9], [9, 8], [8, 11]]);
    // The stretch found merges like the edges named one by one.
    let by_search = merged(tubes, &LOWER_TOP, &found, Keep::Middle).unwrap();
    let by_name = merged(tubes, &LOWER_TOP, &UPPER_BOTTOM, Keep::Middle).unwrap();
    assert_eq!(by_search, by_name);
    // Three edges, 7→6→5→4, find the three right above them: 10, 9, 8 and 11.
    assert_eq!(
        nearest(tubes, &[[4, 5], [5, 6], [6, 7]], 8),
        Ok(vec![[10, 9], [9, 8], [8, 11]])
    );
}

#[test]
fn a_search_with_no_fitting_opening_names_what_it_found() {
    let (points, faces) = two_squares();
    let squares = cage(&points, &faces);
    let (tube_points, tube_faces) = two_tubes();
    // No opening lies wholly at or after control 8.
    assert_eq!(
        nearest(squares, &[[1, 2]], 8),
        Err(Unmerged::NoStretch {
            edges: 1,
            closed: false,
            rims: vec![]
        })
    );
    let mut points = tube_points.clone();
    let mut faces = tube_faces.clone();
    // A fifth face on the lower tube's lower opening makes it an opening of five edges.
    points.push(p(0.5, -1.0, 0.0));
    faces.push(vec![1, 0, 16]);
    let longer = cage(&points, &faces);
    let whole = [[0, 16], [16, 1], [1, 2], [2, 3], [3, 0]];
    assert_eq!(
        nearest(longer, &whole, 8),
        Err(Unmerged::NoStretch {
            edges: 5,
            closed: true,
            rims: vec![4, 4]
        })
    );
    // A stretch of four edges has five controls; the upper tube's openings have four each.
    assert_eq!(
        nearest(longer, &whole[..4], 8),
        Err(Unmerged::NoStretch {
            edges: 4,
            closed: false,
            rims: vec![4, 4]
        })
    );
    // The first rim is checked as for a merge.
    assert_eq!(
        nearest(squares, &[[0, 2]], 4),
        Err(Unmerged::NotOpen { edge: [0, 2] })
    );
}
