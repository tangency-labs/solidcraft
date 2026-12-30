//! Shading normals of a polygon mesh whose faces are each smooth or flat.

use crate::vector;

/// The area vector of a polygon: its direction is the side it turns anticlockwise on, and its
/// length twice the polygon's area (exact for a flat one).
#[must_use]
pub fn area_vector(points: &[[f64; 3]]) -> [f64; 3] {
    let Some((&origin, rest)) = points.split_first() else {
        return [0.0; 3];
    };
    rest.windows(2).fold([0.0; 3], |sum, pair| match pair {
        [a, b] => vector::add(
            sum,
            vector::cross(vector::sub(*a, origin), vector::sub(*b, origin)),
        ),
        _ => sum,
    })
}

/// A unit normal for each corner. `starts` says where each face's corners begin in `corners` and,
/// last, where they end; `smooth` says which faces are smooth (a face it leaves out is flat). A
/// flat face's corners have the face's normal; a smooth face's have the mean, weighted by area, of
/// the smooth faces at the corner's point. A corner no direction can be given for gets Z.
#[must_use]
pub fn corner_normals(
    points: &[[f64; 3]],
    starts: &[u32],
    corners: &[u32],
    smooth: &[bool],
) -> Vec<[f64; 3]> {
    let faces: Vec<&[u32]> = starts
        .iter()
        .zip(starts.iter().skip(1))
        .map(|(&a, &b)| corners.get(a as usize..b as usize).unwrap_or_default())
        .collect();
    let areas: Vec<[f64; 3]> = faces
        .iter()
        .map(|face| {
            let at: Vec<[f64; 3]> = face
                .iter()
                .filter_map(|&p| points.get(p as usize).copied())
                .collect();
            area_vector(&at)
        })
        .collect();
    let is_smooth = |i: usize| smooth.get(i).copied().unwrap_or(false);
    let mut sums = vec![[0.0; 3]; points.len()];
    for (i, (face, area)) in faces.iter().zip(&areas).enumerate() {
        if !is_smooth(i) {
            continue;
        }
        for &p in *face {
            if let Some(sum) = sums.get_mut(p as usize) {
                *sum = vector::add(*sum, *area);
            }
        }
    }
    let mut out = Vec::with_capacity(corners.len());
    for (i, (face, area)) in faces.iter().zip(&areas).enumerate() {
        for &p in *face {
            let shared = sums.get(p as usize).filter(|_| is_smooth(i));
            let direction = |v: &[f64; 3]| vector::length_and_unit(*v).map(|(_, unit)| unit);
            let normal = shared.and_then(direction).or_else(|| direction(area));
            out.push(normal.unwrap_or([0.0, 0.0, 1.0]));
        }
    }
    out
}

/// The normals of a mesh whose points went from `points` to `moved`, when each corner had the one
/// `normals` gives it. A corner shaded flat keeps to its face; another one changes as the mean of
/// the faces at its point does. Where nothing moved a normal stays as it was.
#[must_use]
pub fn moved_normals(
    points: &[[f64; 3]],
    moved: &[[f64; 3]],
    starts: &[u32],
    corners: &[u32],
    normals: &[[f64; 3]],
) -> Vec<[f64; 3]> {
    /// Closer to its face's normal than this cosine a corner is shaded flat.
    const FLAT: f64 = 1.0 - 1e-6;
    let round = vec![true; starts.len()];
    let of = |points, smooth: &[bool]| corner_normals(points, starts, corners, smooth);
    let flat = of(points, &[]).into_iter().zip(of(moved, &[]));
    let mean = of(points, &round).into_iter().zip(of(moved, &round));
    normals
        .iter()
        .zip(flat.zip(mean))
        .map(|(normal, (flat, mean))| {
            let (before, after) = if vector::dot(*normal, flat.0) > FLAT {
                flat
            } else {
                mean
            };
            if before == after {
                return *normal;
            }
            let there = vector::add(*normal, vector::sub(after, before));
            vector::length_and_unit(there).map_or(after, |(_, unit)| unit)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_area_vector_is_twice_the_area_on_the_anticlockwise_side() {
        let square = [[0.0; 3], [3.0, 0.0, 0.0], [3.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        assert_eq!(area_vector(&square), [0.0, 0.0, 12.0]);
        assert_eq!(area_vector(&[]), [0.0; 3]);
    }

    /// A 1 x 1 floor and a 1 x 3 wall sharing an edge: their areas weigh the smooth normal.
    #[test]
    fn smooth_faces_share_their_edge_and_flat_ones_keep_their_own() {
        let points = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 3.0],
            [0.0, 1.0, 3.0],
        ];
        let (starts, corners) = ([0, 4, 8], [0, 1, 2, 3, 3, 2, 4, 5]);
        let flat = corner_normals(&points, &starts, &corners, &[]);
        assert_eq!(flat[2], [0.0, 0.0, 1.0]);
        assert_eq!(flat[5], [0.0, -1.0, 0.0]);
        let both = corner_normals(&points, &starts, &corners, &[true, true]);
        let ten = 10.0_f64.sqrt();
        for at in [2, 3, 4, 5] {
            assert!(
                (both[at][1] + 3.0 / ten).abs() < 1e-15 && (both[at][2] - 1.0 / ten).abs() < 1e-15
            );
        }
        assert_eq!(both[0], [0.0, 0.0, 1.0]);
        let one = corner_normals(&points, &starts, &corners, &[true, false]);
        assert_eq!((one[2], one[5]), ([0.0, 0.0, 1.0], [0.0, -1.0, 0.0]));
    }

    /// A 1 x 1 square whose far side goes up by 1, beside one that stays: 45 degrees.
    #[test]
    fn normals_turn_with_the_faces_that_move() {
        let points = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, -1.0, 0.0],
            [0.0, -1.0, 0.0],
        ];
        let mut moved = points;
        (moved[2][2], moved[3][2]) = (1.0, 1.0);
        let (starts, corners) = ([0, 4, 8], [0, 1, 2, 3, 5, 4, 1, 0]);
        let up = [0.0, 0.0, 1.0];
        let half = 0.5_f64.sqrt();
        let near = |a: [f64; 3], b: [f64; 3]| vector::dot(a, b) > 1.0 - 1e-12;
        let flat = moved_normals(&points, &moved, &starts, &corners, &[up; 8]);
        assert!(
            flat[..4].iter().all(|n| near(*n, [0.0, -half, half])),
            "{flat:?}"
        );
        assert_eq!(flat[4..], [up; 4]);
        // One that leans over X, so is no face's, leans as far over the slope the mean takes.
        let lean = [0.6, 0.0, 0.8];
        let shaded = moved_normals(&points, &moved, &starts, &corners, &[lean; 8]);
        assert!(
            near(shaded[2], vector::unit_or_z([0.6, -half, 0.8 + half - 1.0])),
            "{shaded:?}"
        );
        assert_eq!(shaded[4], lean, "no face at that point moved");
        let same = moved_normals(&points, &points, &starts, &corners, &[lean; 8]);
        assert_eq!(same, [lean; 8]);
    }
}
