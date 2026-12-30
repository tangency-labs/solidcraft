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
}
