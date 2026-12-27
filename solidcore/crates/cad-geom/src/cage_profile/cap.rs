//! The grid of quads that fills a flat ring of controls.
use crate::det;
use crate::ring::Ring;
use crate::sort::SliceSort as _;
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;

/// A turn against the ring's direction smaller than this, in radians, is rounding.
const STRAIGHT: f64 = 1e-9;
/// A grid's corner is not put where the ring turns by less than this share of the mean turn of
/// its controls when another grid avoids that: the quad at such a corner is nearly a triangle.
const WEAK: f64 = 0.25;

/// A grid over a ring of `n` controls.
pub(super) struct Cap {
    /// The controls inside the ring.
    pub(super) points: Vec<Vec3>,
    /// Quads running anticlockwise about the ring's normal. An index below `n` is a control of
    /// the ring, and `n` is the first of `points`.
    pub(super) faces: Vec<[usize; 4]>,
}

/// The turn from `before` through `at` to `after`, positive anticlockwise about `normal`.
fn turn(before: Vec3, at: Vec3, after: Vec3, normal: Vec3) -> f64 {
    let (a, b) = (at - before, after - at);
    det::atan2(a.cross(b).dot(normal), a.dot(b))
}

/// Whether a sharp corner of `ring`, which runs anticlockwise about `normal`, turns inward.
pub(super) fn sharp_corner_turns_inward(ring: &[Vec3], sharp: &[bool], normal: Vec3) -> bool {
    Ring::new(ring.to_vec())
        .corners()
        .zip(sharp)
        .any(|((before, at, after), &sharp)| sharp && turn(*before, *at, *after, normal) < 0.0)
}

/// Fills `ring`, an even number of controls anticlockwise about `normal`, with one grid. The
/// grid has four corners, each a single quad's corner on the ring, and its opposite sides have
/// as many edges as each other. A corner belongs where the ring turns, as at a corner of the
/// profile: the grids are tried from the one with the fewest corners on a stretch that turns by
/// less than [`WEAK`] of the mean turn, then the squarest, then the one that starts earliest on
/// the ring. The first whose quads are all convex is the cap; `None` when none is.
pub(super) fn grid(ring: &[Vec3], normal: Vec3) -> Option<Cap> {
    let count = ring.len();
    let half = count / 2;
    if count < 4 || !count.is_multiple_of(2) {
        return None;
    }
    let turns: Vec<f64> = Ring::new(ring.to_vec())
        .corners()
        .map(|(before, at, after)| turn(*before, *at, *after, normal))
        .collect();
    // The controls of a ring that runs once round turn by a full turn in all.
    let weak = WEAK * std::f64::consts::TAU / count as f64;
    let mut layouts: Vec<[usize; 4]> = (0..half)
        .flat_map(|start| (1..half).map(move |along| [start, along]))
        .map(|[start, along]| {
            let corners = [start, start + along, start + half, start + half + along];
            let on_weak = corners
                .iter()
                .filter(|&&at| turns.get(at % count).is_none_or(|&turn| turn < weak))
                .count();
            [on_weak, along.abs_diff(half - along), start, along]
        })
        .collect();
    layouts.sort_erased();
    layouts
        .into_iter()
        .find_map(|[_, _, start, along]| filled(ring, start, along, normal))
}

/// The grid whose first corner is the ring's control `start` and whose bottom side runs `along`
/// edges on from it. The controls inside blend the four sides (a bilinearly blended Coons
/// patch). `None` when a quad of it is not convex.
fn filled(ring: &[Vec3], start: usize, along: usize, normal: Vec3) -> Option<Cap> {
    let count = ring.len();
    let half = count / 2;
    let across = half - along;
    // The ring's control `steps` on from the grid's first corner.
    let on_ring = |steps: usize| (start + steps).checked_rem(count);
    let mut points = Vec::new();
    let mut faces = Vec::new();
    // The grid's nodes row by row, each row from the grid's left side to its right: the ring
    // runs along the bottom row, up the right side, back along the top row and down the left.
    let mut nodes = Vec::<(usize, Vec3)>::new();
    let node = |nodes: &[(usize, Vec3)], column: usize, row: usize| {
        nodes.get(row * (along + 1) + column).copied()
    };
    for row in 0..=across {
        for column in 0..=along {
            let rim = if row == 0 {
                Some(column)
            } else if column == along {
                Some(along + row)
            } else if row == across {
                Some(half + along - column)
            } else if column == 0 {
                Some(count - row)
            } else {
                None
            };
            let placed = if let Some(steps) = rim {
                let index = on_ring(steps)?;
                (index, *ring.get(index)?)
            } else {
                let rim = |steps: usize| on_ring(steps).and_then(|index| ring.get(index)).copied();
                let (u, v) = (column as f64 / along as f64, row as f64 / across as f64);
                let [bottom, right] = [rim(column)?, rim(along + row)?];
                let [top, left] = [rim(half + along - column)?, rim(count - row)?];
                let [c00, c10] = [rim(0)?, rim(along)?];
                let [c11, c01] = [rim(half)?, rim(half + along)?];
                let sides = bottom * (1.0 - v) + top * v + left * (1.0 - u) + right * u;
                let corners = c00 * ((1.0 - u) * (1.0 - v))
                    + c10 * (u * (1.0 - v))
                    + c01 * ((1.0 - u) * v)
                    + c11 * (u * v);
                points.push(sides - corners);
                (count + points.len() - 1, sides - corners)
            };
            nodes.push(placed);
            // The quad this node completes, checked at once: a grid that folds mostly does so in its
            // first row.
            if let (Some(left), Some(below)) = (column.checked_sub(1), row.checked_sub(1)) {
                let quad = [
                    node(&nodes, left, below)?,
                    node(&nodes, column, below)?,
                    placed,
                    node(&nodes, left, row)?,
                ];
                if !convex(quad.map(|(_, at)| at), normal) {
                    return None;
                }
                faces.push(quad.map(|(index, _)| index));
            }
        }
    }
    Some(Cap { points, faces })
}

/// Whether a flat quad runs anticlockwise about `normal` without a corner that turns back.
fn convex(quad: [Vec3; 4], normal: Vec3) -> bool {
    let ring = Ring::new(quad.to_vec());
    ring.area_vector().dot(normal) > 0.0
        && ring
            .corners()
            .all(|(before, at, after)| turn(*before, *at, *after, normal) >= -STRAIGHT)
}
