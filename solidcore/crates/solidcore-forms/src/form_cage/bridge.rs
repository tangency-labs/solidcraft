//! Bridge: the rings of points that a bridge of several rows of faces puts between two openings
//! of a cage.
//!
//! A bridge joins each point of one opening to a point of the other; such a pair is a strand.
//! With more than one row of faces across the gap, every strand gets one point per ring. The
//! points of a strand lie on a cubic curve from its first point to its second (a cubic Hermite
//! curve), at equal steps of the curve's parameter. The curve leaves the first point in the
//! direction in which the cage's faces reach the opening there and arrives at the second point
//! against the direction in which the faces reach that opening, so the bridged cage runs on
//! from both sides without a kink. Both end tangents are as long as the straight line between
//! the two points. Where both directions already point along that line, the curve is the line,
//! evenly divided. An end where the faces give no direction takes the line's.
//!
//! The curve cannot tell where it has room. An opening in a wall that the strand leaves square
//! to the wall is reached along the wall, towards the middle of the opening, so the rings
//! there are narrower than the opening, by up to 4/27 of the strand's length for one such end.
//! The blend factor scales this: each end tangent mixes the straight line with the faces'
//! direction at the line's length, by the share `blend`, and 0 gives the straight line.

use super::projection::bounded;
use super::{bad, unit, MAX_FACES, MAX_POINTS};
use solidcore_kernel::{Result, Vec3};
use std::collections::{BTreeMap, BTreeSet};

/// The most rows of faces a bridge may have.
pub const MAX_SEGMENTS: usize = 64;
/// The most strands a bridge may have.
pub const MAX_STRANDS: usize = 256;
/// The most face corners a cage may have here: 32 per face of the largest cage.
const MAX_CORNERS: usize = 32 * MAX_FACES;

fn at(points: &[Vec3], id: usize) -> Result<Vec3> {
    let point = points.get(id).copied();
    point.ok_or_else(|| bad("a bridge strand or a face names a point the cage does not have"))
}

/// The unit sum of the unit directions from each of `others` to `point`.
fn away(points: &[Vec3], point: Vec3, others: &[usize]) -> Result<Option<Vec3>> {
    let mut sum = Vec3::ZERO;
    for &other in others {
        if let Some(direction) = unit(point - at(points, other)?) {
            sum += direction;
        }
    }
    Ok(unit(sum))
}

/// Whether two runs of edges face opposite ways, so that a bridge between them would cross
/// itself. Each run is given by its two ends, in the order in which the bridge joins them. They
/// do where the runs point against each other and their ends lie closer together the other way
/// round.
pub fn face_opposite_ways([start, end]: [Vec3; 2], [other_start, other_end]: [Vec3; 2]) -> bool {
    let joined = start.distance(other_start) + end.distance(other_end);
    let crossed = start.distance(other_end) + end.distance(other_start);
    crossed < joined && (end - start).dot(other_end - other_start) < 0.0
}

/// The direction in which the faces of the cage reach the opening at each of `ends`, as a unit
/// vector that points out of the faces, across the rim.
///
/// At a point with edges that two faces share, it is the way those edges arrive: the unit sum
/// of the unit directions from their other ends to the point. A regular rim point of a quad
/// cage has one such edge, and the direction continues it. A point with rim edges only, such
/// as the corner of a sheet, takes its rim edges the same way, which points diagonally out of
/// the corner; where one of them is in `joined`, only the other counts. A point no face names,
/// or whose edges cancel, has no direction.
fn directions(
    points: &[Vec3],
    faces: &[Vec<usize>],
    ends: &BTreeSet<usize>,
    joined: &BTreeSet<[usize; 2]>,
) -> Result<BTreeMap<usize, Vec3>> {
    // How many faces have each edge at an end, keyed by the end and the edge's other point.
    let mut uses: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for face in faces {
        let corners = face.iter().copied();
        for (a, b) in corners.clone().zip(corners.cycle().skip(1)) {
            for (end, other) in [(a, b), (b, a)] {
                if ends.contains(&end) && end != other {
                    *uses.entry((end, other)).or_default() += 1;
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    for &end in ends {
        let (mut shared, mut rim, mut own) = (Vec::new(), Vec::new(), Vec::new());
        for (&(_, other), &count) in uses.range((end, 0)..=(end, usize::MAX)) {
            if count > 1 {
                shared.push(other);
            } else if joined.contains(&[end.min(other), end.max(other)]) {
                own.push(other);
            } else {
                rim.push(other);
            }
        }
        if rim.is_empty() {
            rim = own;
        }
        let point = at(points, end)?;
        let direction = match away(points, point, &shared)? {
            Some(direction) => Some(direction),
            None => away(points, point, &rim)?,
        };
        if let Some(direction) = direction {
            out.insert(end, direction);
        }
    }
    Ok(out)
}

/// The points of the rings between two openings that `strands` join with `segments` rows of
/// faces: `segments - 1` rings, from the first opening to the second, each with one point per
/// strand in the order of `strands`. One row of faces has no ring.
///
/// A strand is the cage point it leaves on the first opening and the one it reaches on the
/// second; `faces` are the faces of the cage before the bridge, which give each end its
/// direction (see the module text).
///
/// `joined` are the edges of the two sides where they are runs of edges and not whole
/// openings, and empty otherwise. They give no direction, so at the end of a run the strand
/// goes straight on from the rim edge past it.
///
/// `blend` from 0 to 1: each end tangent mixes the strand's straight line with the faces'
/// direction at the line's length, by the share `blend`. 0 gives straight strands, evenly
/// divided, 1 the full direction.
///
/// # Errors
/// `segments` outside 1..=[`MAX_SEGMENTS`], a `blend` outside 0..=1, no strand or more than
/// [`MAX_STRANDS`], a strand or a face that names a point the cage does not have, points
/// outside the Form coordinate budget, before or after, and cages over their budget.
pub fn bridge_rings(
    points: &[Vec3],
    faces: &[Vec<usize>],
    strands: &[[usize; 2]],
    joined: &[[usize; 2]],
    segments: usize,
    blend: f64,
) -> Result<Vec<Vec3>> {
    if !(1..=MAX_SEGMENTS).contains(&segments) {
        return Err(bad("a bridge takes 1 to 64 rows of faces"));
    }
    if !(0.0..=1.0).contains(&blend) {
        return Err(bad("a bridge takes a blend from 0 to 1"));
    }
    if strands.is_empty() || strands.len() > MAX_STRANDS {
        return Err(bad("a bridge takes 1 to 256 strands"));
    }
    if points.is_empty() || points.len() > MAX_POINTS || points.iter().any(|&point| !bounded(point))
    {
        return Err(bad(
            "a bridge needs finite points within the Form coordinate budget",
        ));
    }
    if faces.len() > MAX_FACES || faces.iter().map(Vec::len).sum::<usize>() > MAX_CORNERS {
        return Err(bad("bridge cage budget exceeded"));
    }
    if faces.iter().flatten().any(|&id| id >= points.len()) {
        return Err(bad("a face names a point the cage does not have"));
    }
    if joined.iter().flatten().any(|&id| id >= points.len()) {
        return Err(bad("a joined edge names a point the cage does not have"));
    }
    let ends: BTreeSet<usize> = strands.iter().flatten().copied().collect();
    let joined: BTreeSet<[usize; 2]> = joined.iter().map(|&[a, b]| [a.min(b), a.max(b)]).collect();
    let leaves = directions(points, faces, &ends, &joined)?;
    // Each strand's two ends and the tangents of its curve at them.
    let mut curves = Vec::new();
    for &[from, to] in strands {
        let (start, end) = (at(points, from)?, at(points, to)?);
        let line = end - start;
        let reach = line.length();
        // Between the line itself and the faces' direction at the line's length.
        let toward = |out: Vec3| line * (1.0 - blend) + out * (reach * blend);
        let leave = leaves.get(&from).map_or(line, |out| toward(*out));
        let arrive = leaves.get(&to).map_or(line, |out| toward(*out * -1.0));
        curves.push((start, leave, end, arrive));
    }
    let mut rings = Vec::new();
    for ring in 1..segments {
        let t = ring as f64 / segments as f64;
        let (t2, t3) = (t * t, t * t * t);
        // The cubic Hermite basis: the two ends and their tangents.
        let weights = [
            2.0 * t3 - 3.0 * t2 + 1.0,
            t3 - 2.0 * t2 + t,
            3.0 * t2 - 2.0 * t3,
            t3 - t2,
        ];
        for &(start, leave, end, arrive) in &curves {
            let point =
                start * weights[0] + leave * weights[1] + end * weights[2] + arrive * weights[3];
            if !bounded(point) {
                return Err(bad("bridge points exceed the Form coordinate budget"));
            }
            rings.push(point);
        }
    }
    Ok(rings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-12
    }
    /// The rings at full blend.
    fn full(
        points: &[Vec3],
        faces: &[Vec<usize>],
        strands: &[[usize; 2]],
        segments: usize,
    ) -> Result<Vec<Vec3>> {
        bridge_rings(points, faces, strands, &[], segments, 1.0)
    }

    /// Two square tubes of 2 mm on the Z axis, each one row of faces: the lower from z = -1 to
    /// its opening at z = 0, the upper from its opening at z = 3 up to z = 4. Points 0..4 are
    /// the lower opening, 4..8 its far end, 8..12 the upper opening, 12..16 its far end.
    fn tubes() -> (Vec<Vec3>, Vec<Vec<usize>>) {
        let corner = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        let mut points = Vec::new();
        for z in [0.0, -1.0, 3.0, 4.0] {
            points.extend(corner.iter().map(|&(x, y)| Vec3::new(x, y, z)));
        }
        let mut faces = Vec::new();
        for i in 0..4 {
            let j = (i + 1) % 4;
            faces.push(vec![i, j, 4 + j, 4 + i]);
            faces.push(vec![8 + i, 12 + i, 12 + j, 8 + j]);
        }
        (points, faces)
    }

    #[test]
    fn rings_between_tubes_in_line_divide_the_straight_strands_evenly() {
        let (points, faces) = tubes();
        let strands: Vec<[usize; 2]> = (0..4).map(|i| [i, 8 + i]).collect();
        // One row of faces has no ring.
        assert!(full(&points, &faces, &strands, 1).unwrap().is_empty());
        // Each wall edge arrives along +Z below and along -Z above, so both tangents are the
        // strand's own line (0, 0, 3): three rows put the rings at z = 1 and z = 2.
        let rings = full(&points, &faces, &strands, 3).unwrap();
        assert_eq!(rings.len(), 8);
        for (ring, z) in [(0, 1.0), (1, 2.0)] {
            for i in 0..4 {
                let want = Vec3::new(points[i].x, points[i].y, z);
                assert!(close(rings[ring * 4 + i], want), "{ring} {i}");
            }
        }
        // The strands in another order give the same points in that order.
        let turned: Vec<[usize; 2]> = (0..4).map(|i| [(i + 1) % 4, 8 + (i + 1) % 4]).collect();
        let again = full(&points, &faces, &turned, 3).unwrap();
        for i in 0..4 {
            assert!(close(again[i], rings[(i + 1) % 4]));
        }
    }

    #[test]
    fn the_sides_of_a_strip_run_straight_on_from_its_end() {
        // Two faces of 10 by 10 mm in line, 20 mm apart; their facing ends are 1-2 and 4-7.
        let square = |x: f64| [(x, 0.0), (x + 10.0, 0.0), (x + 10.0, 10.0), (x, 10.0)];
        let points: Vec<Vec3> = [square(0.0), square(30.0)]
            .iter()
            .flatten()
            .map(|&(x, y)| Vec3::new(x, y, 0.0))
            .collect();
        let faces = [vec![0, 1, 2, 3], vec![4, 5, 6, 7]];
        let (strands, joined) = ([[1, 4], [2, 7]], [[1, 2], [7, 4]]);
        let rows = bridge_rings(&points, &faces, &strands, &joined, 2, 1.0).unwrap();
        assert!(close(rows[0], Vec3::new(20.0, 0.0, 0.0)));
        assert!(close(rows[1], Vec3::new(20.0, 10.0, 0.0)));
        // With the ends' own edges in it, the direction at a corner is its diagonal.
        let flared = full(&points, &faces, &strands, 2).unwrap();
        assert!(flared[0].y < -1.0 && flared[1].y > 11.0, "{flared:?}");
        assert!(bridge_rings(&points, &faces, &strands, &[[1, 9]], 2, 1.0).is_err());
        // Where a run goes around a corner of the sheet, no rim edge goes on past it there, and
        // the corner keeps its diagonal.
        let around = [[0, 1], [1, 2], [7, 4]];
        let corner = bridge_rings(&points, &faces, &[[1, 4]], &around, 2, 1.0).unwrap();
        assert!(corner[0].y < -1.0, "{corner:?}");
    }

    #[test]
    fn runs_face_opposite_ways_where_a_bridge_would_cross_itself() {
        let run = |[ax, ay]: [f64; 2], [bx, by]: [f64; 2]| {
            [Vec3::new(ax, ay, 0.0), Vec3::new(bx, by, 0.0)]
        };
        // Two upright runs 20 mm apart, the second going up and then down.
        let up = run([0.0, 0.0], [0.0, 10.0]);
        assert!(!face_opposite_ways(up, run([20.0, 0.0], [20.0, 10.0])));
        assert!(face_opposite_ways(up, run([20.0, 10.0], [20.0, 0.0])));
        // The arms of a V point against each other (-4 * 4 + 3 * 3 = -7), but its near ends are
        // joined: 1 + 9 mm, against twice sqrt(34) = 5.83 mm the other way round.
        assert!(!face_opposite_ways(
            run([0.0, 0.0], [-4.0, 3.0]),
            run([1.0, 0.0], [5.0, 3.0])
        ));
        // The other way round is shorter, 14.9 + 1.4 mm against 11 + 9.1 mm, but the runs do not
        // point against each other (10 * 0 + 1 * 10 = 10).
        assert!(!face_opposite_ways(
            run([0.0, 0.0], [10.0, 1.0]),
            run([11.0, 0.0], [11.0, 10.0])
        ));
    }

    #[test]
    fn a_strand_without_faces_is_the_straight_line() {
        let points = [Vec3::new(1.0, 2.0, 3.0), Vec3::new(5.0, -2.0, 11.0)];
        // No face gives a direction: quarter steps along (4, -4, 8).
        let rings = full(&points, &[], &[[0, 1]], 4).unwrap();
        let want = [
            Vec3::new(2.0, 1.0, 5.0),
            Vec3::new(3.0, 0.0, 7.0),
            Vec3::new(4.0, -1.0, 9.0),
        ];
        assert_eq!(rings.len(), 3);
        for (got, want) in rings.iter().zip(want) {
            assert!(close(*got, want), "{got:?}");
        }
    }

    #[test]
    fn a_strand_turns_a_corner_between_the_directions_of_its_two_ends() {
        // Two strips, each two faces wide in Z (z = 0, 1, 2). The first runs from x = -1 to its
        // end at (0, 0); the second from y = 2 down to its end at (1, 1). Points 0..3 and 6..9
        // are the two ends, 3..6 and 9..12 the rows behind them.
        let mut points = Vec::new();
        for (x, y) in [(0.0, 0.0), (-1.0, 0.0), (1.0, 1.0), (1.0, 2.0)] {
            points.extend((0..3).map(|z| Vec3::new(x, y, f64::from(z))));
        }
        let faces = [
            vec![3, 0, 1, 4],
            vec![4, 1, 2, 5],
            vec![6, 9, 10, 7],
            vec![7, 10, 11, 8],
        ];
        // The middle strand, from point 1 to point 7: the edge two faces share arrives at
        // (0, 0) along +X and at (1, 1) along -Y, so the strand leaves along +X and arrives
        // along +Y. Both tangents are sqrt(2) long, the length of the line.
        // t = 1/2: (start + end) / 2 + (leave - arrive) / 8
        //   = (0.5, 0.5) + sqrt(2) / 8 * (1, -1) = (0.676776695..., 0.323223304...).
        let middle = full(&points, &faces, &[[1, 7]], 2).unwrap();
        let (x, y) = (0.676_776_695_296_636_9, 0.323_223_304_703_363_1);
        assert!(close(middle[0], Vec3::new(x, y, 1.0)), "{:?}", middle[0]);
        // t = 1/4: the weights are 27/32, 9/64, 5/32 and -3/64:
        //   x = 5/32 + 9/64 * sqrt(2) = 0.355123782...,
        //   y = 5/32 - 3/64 * sqrt(2) = 0.089958739....
        // t = 3/4 is its mirror image in the line x + y = 1.
        let rings = full(&points, &faces, &[[1, 7]], 4).unwrap();
        let (x, y) = (0.355_123_782_208_716_5, 0.089_958_739_263_761_16);
        assert!(close(rings[0], Vec3::new(x, y, 1.0)), "{:?}", rings[0]);
        assert!(close(rings[1], middle[0]));
        let mirrored = Vec3::new(1.0 - y, 1.0 - x, 1.0);
        assert!(close(rings[2], mirrored), "{:?}", rings[2]);
        // The strand at the side of the strips, from point 0 to point 6, has rim edges only.
        // At (0, 0, 0) they come from (-1, 0, 0) and (0, 0, 1): it leaves along (1, 0, -1) /
        // sqrt(2). At (1, 1, 0) they come from (1, 2, 0) and (1, 1, 1): the faces reach it
        // along (0, -1, -1) / sqrt(2), so it arrives along (0, 1, 1) / sqrt(2).
        // t = 1/2: (0.5, 0.5, 0) + ((1, 0, -1) - (0, 1, 1)) / 8 = (0.625, 0.375, -0.25).
        let side = full(&points, &faces, &[[0, 6]], 2).unwrap();
        assert!(close(side[0], Vec3::new(0.625, 0.375, -0.25)), "{side:?}");
        // Blend 0 keeps both strands straight: quarter steps along (1, 1, 0).
        let straight = bridge_rings(&points, &faces, &[[1, 7], [0, 6]], &[], 4, 0.0).unwrap();
        for (ring, at) in [0.25, 0.5, 0.75].into_iter().enumerate() {
            assert!(close(straight[2 * ring], Vec3::new(at, at, 1.0)));
            assert!(close(straight[2 * ring + 1], Vec3::new(at, at, 0.0)));
        }
        // Blend 1/2: each tangent is half the line (1, 1, 0) and half the faces' direction at
        // the line's length. The line's halves cancel in (leave - arrive) / 8, so the middle
        // moves half as far from the line's as at full blend:
        // (0.5, 0.5) + sqrt(2) / 16 * (1, -1), and (0.5625, 0.4375, -0.125) at the side.
        let half = bridge_rings(&points, &faces, &[[1, 7], [0, 6]], &[], 2, 0.5).unwrap();
        let (x, y) = (0.588_388_347_648_318_4, 0.411_611_652_351_681_6);
        assert!(close(half[0], Vec3::new(x, y, 1.0)), "{:?}", half[0]);
        assert!(
            close(half[1], Vec3::new(0.5625, 0.4375, -0.125)),
            "{half:?}"
        );
        // t = 1/4 at blend 1/2: leave = (1 + sqrt(2), 1, 0) / 2, arrive = (1, 1 + sqrt(2), 0) / 2:
        //   x = 5/32 + 9/128 * (1 + sqrt(2)) - 3/128 = 0.302561891...,
        //   y = 5/32 + 9/128 - 3/128 * (1 + sqrt(2)) = 0.169979369....
        let quarter = bridge_rings(&points, &faces, &[[1, 7]], &[], 4, 0.5).unwrap();
        let (x, y) = (0.302_561_891_104_358_3, 0.169_979_369_631_880_6);
        assert!(close(quarter[0], Vec3::new(x, y, 1.0)), "{:?}", quarter[0]);
    }

    #[test]
    fn a_sheet_corner_leaves_diagonally_and_two_shared_edges_between_them() {
        // One quad from (-1, -1) to (0, 0). Its corner at the origin has rim edges only, from
        // (-1, 0) and from (0, -1): it leaves along (1, 1) / sqrt(2). Point 4 is in no face.
        let points = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(-1.0, -1.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(3.0, 1.0, 0.0),
        ];
        let sheet = [vec![0, 1, 2, 3]];
        // The line is (3, 1), sqrt(10) long: leave = (sqrt(5), sqrt(5)), arrive = (3, 1).
        // t = 1/2: (1.5, 0.5) + ((sqrt(5) - 3) / 8, (sqrt(5) - 1) / 8).
        let ring = full(&points, &sheet, &[[0, 4]], 2).unwrap();
        let want = Vec3::new(1.404_508_497_187_473_7, 0.654_508_497_187_473_7, 0.0);
        assert!(close(ring[0], want), "{:?}", ring[0]);
        // Two triangles and a quad around the origin: the edges from (-1, 0) and (0, -1) are
        // each shared by two faces now, the edges from (-1, 1) and (1, -1) are rim. The shared
        // ones decide, and their unit sum is the same diagonal.
        let fan_points = [
            points[0],
            points[1],
            points[2],
            points[3],
            points[4],
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(1.0, -1.0, 0.0),
        ];
        let fan = [vec![0, 1, 2, 3], vec![0, 5, 1], vec![0, 3, 6]];
        let ring = full(&fan_points, &fan, &[[0, 4]], 2).unwrap();
        assert!(close(ring[0], want), "{:?}", ring[0]);
        // Without the quad both edges are rim again and the two outer rim edges join them:
        // from (-1, 0), (0, -1), (-1, 1) and (1, -1) the unit sum is still that diagonal.
        let ring = full(&fan_points, &fan[1..], &[[0, 4]], 2).unwrap();
        assert!(close(ring[0], want), "{:?}", ring[0]);
        // Two triangles that share the edge from (0, -1) to the origin, with rim edges from
        // (-1, 0) and (1, 0). The shared edge decides: it arrives along +Y. Point 4 is 2 mm up.
        let across = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 4.0, 2.0),
        ];
        let halves = [vec![0, 1, 2], vec![0, 2, 3]];
        // The line is (0, 4, 2), sqrt(20) long: leave = (0, sqrt(20), 0), arrive = (0, 4, 2).
        // t = 1/2: (0, 2, 1) + ((0, sqrt(20), 0) - (0, 4, 2)) / 8.
        let ring = full(&across, &halves, &[[0, 4]], 2).unwrap();
        let want = Vec3::new(0.0, 2.059_016_994_374_947_5, 0.75);
        assert!(close(ring[0], want), "{:?}", ring[0]);
        // As one face the origin has its two rim edges only, from (-1, 0) and from (1, 0).
        // They cancel, so there is no direction: the middle of the straight line.
        let whole = [vec![1, 0, 3, 2]];
        let ring = full(&across, &whole, &[[0, 4]], 2).unwrap();
        assert!(close(ring[0], Vec3::new(0.0, 2.0, 1.0)), "{:?}", ring[0]);
    }

    #[test]
    fn bad_counts_points_and_strands_are_refused() {
        let (points, faces) = tubes();
        let strands = [[0, 8]];
        for segments in [0, MAX_SEGMENTS + 1, usize::MAX] {
            assert!(full(&points, &faces, &strands, segments).is_err());
        }
        assert!(full(&points, &faces, &strands, MAX_SEGMENTS).is_ok());
        for blend in [-0.001, 1.001, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(bridge_rings(&points, &faces, &strands, &[], 2, blend).is_err());
        }
        assert!(bridge_rings(&points, &faces, &strands, &[], 2, 0.0).is_ok());
        assert!(full(&points, &faces, &[], 2).is_err());
        assert!(full(&points, &faces, &vec![[0, 8]; MAX_STRANDS + 1], 2).is_err());
        assert!(full(&points, &faces, &[[0, 16]], 2).is_err());
        assert!(full(&points, &[vec![0, 1, 16]], &strands, 2).is_err());
        assert!(full(&[], &[], &strands, 2).is_err());
        let mut far = points.clone();
        far[3] = Vec3::new(f64::NAN, 0.0, 0.0);
        assert!(full(&far, &faces, &strands, 2).is_err());
        far[3] = Vec3::new(100_001.0, 0.0, 0.0);
        assert!(full(&far, &faces, &strands, 2).is_err());
        // Tangents as long as the line can carry a ring out of the coordinate budget. Two ends
        // at x = 99 999, 80 000 apart: the faces reach both along (1, 0, -1) / sqrt(2), so the
        // middle swings out by a quarter of 80 000 that way, to x = 99 999 + 14 142. Without
        // the faces the strand is the straight line and stays inside.
        let wide = [
            Vec3::new(99_999.0, -40_000.0, 0.0),
            Vec3::new(99_998.0, -40_000.0, 0.0),
            Vec3::new(99_999.0, 40_000.0, 0.0),
            Vec3::new(99_998.0, 40_000.0, 0.0),
            Vec3::new(99_999.0, -40_000.0, 1.0),
            Vec3::new(99_998.0, -40_000.0, 1.0),
            Vec3::new(99_999.0, 40_000.0, 1.0),
            Vec3::new(99_998.0, 40_000.0, 1.0),
        ];
        let strips = [vec![0, 1, 5, 4], vec![2, 6, 7, 3]];
        assert!(full(&wide, &strips, &[[0, 2]], 2).is_err());
        assert!(full(&wide, &[], &[[0, 2]], 2).is_ok());
    }
}
