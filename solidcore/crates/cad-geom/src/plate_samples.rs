//! The points and lines a wall scan is asked about over a rectangular plate with round or slotted
//! holes, such as an end plate's over the face it bolts to ([`plate_samples`]): per hole its
//! centre, its rim and its slot's straight sides, then a grid over the plate; lines across and up
//! the plate; and its outline with the corner chamfers cut. Points are `[x, y]` in the plate's
//! plane.

use std::ops::Range;

use crate::det;

/// Points round each hole's rim.
pub const RIM: usize = 16;
/// The farthest apart the points along a slot's straight sides lie, mm.
const SIDE_STEP: f64 = 5.0;
/// How far inside the hole's edge its rim points lie, mm (at most half its radius), so an existing
/// hole of exactly its size reads open rather than grazing that hole's wall.
const RIM_INSET: f64 = 0.05;
/// The widest spacing of the grid over the plate, mm.
const GRID_SPACING: f64 = 20.0;
/// The most grid intervals along each side of the plate (16 x 16 points at most).
pub const GRID: usize = 15;
/// The plate's own scan lines each way, evenly through it.
pub const PLATE_LINES: usize = 4;

/// A hole [`plate_samples`] asks about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateHole {
    /// Its centre.
    pub centre: [f64; 2],
    /// Its slot centreline's ends (the same point twice for a round hole).
    pub ends: [[f64; 2]; 2],
    /// Whether its slot runs along y.
    pub vertical: bool,
}

/// What [`plate_samples`] asks about.
#[derive(Clone, Debug, PartialEq)]
pub struct PlateSamples {
    /// Per hole its centre, rim and slot sides, then the grid.
    pub points: Vec<[f64; 2]>,
    /// Each hole's points, by range in `points`.
    pub holes: Vec<Range<usize>>,
    /// The grid's, by range in `points`.
    pub plate: Range<usize>,
    /// The plate's outline, the corner chamfers cut.
    pub outline: Vec<[f64; 2]>,
    /// Lines across the plate, then up it, each from its first point to its second, inside its
    /// outline.
    pub lines: Vec<([f64; 2], [f64; 2])>,
}

/// The points and lines over the plate `[x0, y0, x1, y1]` with corner chamfers `chamfer` (0 for
/// none) and holes of radius `radius`. Per hole its centre, [`RIM`] points
/// round its rim (a little inside it) and, for a slot `slot` long, points along its straight
/// sides at most 5 mm apart, as many as `cap` points in all leaves after the centres, rims and
/// grid; then a grid at most 20 mm apart (at most [`GRID`] intervals each way) with its edges on
/// the plate's, the chamfered corners left out; and [`PLATE_LINES`] lines each way, evenly
/// through the plate and short of the chamfered corners.
#[must_use]
pub fn plate_samples(
    plate: [f64; 4],
    chamfer: f64,
    holes: &[PlateHole],
    radius: f64,
    slot: f64,
    cap: usize,
) -> PlateSamples {
    let [x0, y0, x1, y1] = plate;
    let r = radius;
    let rim = r - RIM_INSET.min(r / 2.0);
    let mut points = Vec::new();
    let mut ranges = Vec::with_capacity(holes.len());
    // What the slots' sides may ask, each side of each hole alike, within the cap after the holes'
    // centres and rims and the grid: long slots with many holes are sampled sparser.
    let fixed = holes.len() * (1 + RIM) + (GRID + 1) * (GRID + 1);
    let per_side = cap.saturating_sub(fixed) / (2 * holes.len()).max(1);
    for &PlateHole {
        centre,
        ends: [a, b],
        vertical,
    } in holes
    {
        let start = points.len();
        points.push(centre);
        for i in 0..RIM {
            let t = std::f64::consts::TAU * i as f64 / RIM as f64;
            let (c, s) = (det::cos(t), det::sin(t));
            // The half circle round the slot end the direction points to.
            let end = if (if vertical { s } else { c }) >= 0.0 {
                b
            } else {
                a
            };
            points.push([end[0] + rim * c, end[1] + rim * s]);
        }
        if slot > 0.0 {
            // Along the slot's straight sides, at most SIDE_STEP apart (the rim has their ends),
            // or as many as the cap leaves.
            let side = if vertical { [rim, 0.0] } else { [0.0, rim] };
            let n = ((slot / SIDE_STEP).ceil().min(cap as f64) as usize)
                .max(2)
                .min(per_side + 1);
            for i in 1..n {
                let t = i as f64 / n as f64;
                let on = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                points.push([on[0] + side[0], on[1] + side[1]]);
                points.push([on[0] - side[0], on[1] - side[1]]);
            }
        }
        ranges.push(start..points.len());
    }
    // A grid at most GRID_SPACING apart, its edges on the plate's, the chamfered corners left out.
    let c = chamfer.max(0.0);
    let steps = |span: f64| ((span / GRID_SPACING).ceil() as usize).clamp(1, GRID);
    let (nx, ny) = (steps(x1 - x0), steps(y1 - y0));
    let start = points.len();
    for i in 0..=nx {
        for j in 0..=ny {
            let (x, y) = (
                x0 + (x1 - x0) * i as f64 / nx as f64,
                y0 + (y1 - y0) * j as f64 / ny as f64,
            );
            let corner = [x - x0, x1 - x]
                .iter()
                .any(|dx| [y - y0, y1 - y].iter().any(|dy| dx + dy < c));
            if !corner {
                points.push([x, y]);
            }
        }
    }
    let grid = start..points.len();
    // Lines evenly through the plate each way, short of the chamfered corners: at `s` between
    // `lo` and `hi`, from `from` to `to` across, cut back by the chamfer.
    let at =
        |lo: f64, hi: f64, i: usize| lo + (hi - lo) * (2 * i + 1) as f64 / (2 * PLATE_LINES) as f64;
    let cut = |lo: f64, hi: f64, s: f64| (c - (s - lo).min(hi - s)).max(0.0);
    let mut lines = Vec::with_capacity(2 * PLATE_LINES);
    for i in 0..PLATE_LINES {
        let s = at(y0, y1, i);
        let k = cut(y0, y1, s);
        lines.push(([x0 + k, s], [x1 - k, s]));
    }
    for i in 0..PLATE_LINES {
        let s = at(x0, x1, i);
        let k = cut(x0, x1, s);
        lines.push(([s, y0 + k], [s, y1 - k]));
    }
    let outline = if c > 0.0 {
        vec![
            [x0 + c, y0],
            [x1 - c, y0],
            [x1, y0 + c],
            [x1, y1 - c],
            [x1 - c, y1],
            [x0 + c, y1],
            [x0, y1 - c],
            [x0, y0 + c],
        ]
    } else {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    };
    PlateSamples {
        points,
        holes: ranges,
        plate: grid,
        outline,
        lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A round hole and a slot on a 100 x 100 plate with 10 mm chamfers: each hole's centre, rim
    /// and slot sides, then the 6 x 6 grid less its chamfered corners, and four lines each way.
    #[test]
    fn a_plate_asks_its_holes_then_its_grid() {
        let round = PlateHole {
            centre: [20.0, 20.0],
            ends: [[20.0, 20.0]; 2],
            vertical: false,
        };
        let slot = PlateHole {
            centre: [50.0, 50.0],
            ends: [[50.0, 40.0], [50.0, 60.0]],
            vertical: true,
        };
        let s = plate_samples(
            [0.0, 0.0, 100.0, 100.0],
            10.0,
            &[round, slot],
            5.0,
            0.0,
            4096,
        );
        assert_eq!(s.holes, vec![0..17, 17..34]);
        assert_eq!(s.points.first(), Some(&[20.0, 20.0]));
        assert_eq!(s.points.get(1), Some(&[20.0 + (5.0 - 0.05), 20.0]));
        assert_eq!(s.plate, 34..34 + 36 - 4);
        assert_eq!(s.outline.len(), 8);
        assert_eq!(s.lines.len(), 8);
        assert_eq!(s.lines.first(), Some(&([0.0, 12.5], [100.0, 12.5])));
        let sides = plate_samples([0.0, 0.0, 100.0, 100.0], 0.0, &[slot], 5.0, 20.0, 4096);
        // 20 mm of slot at 5 mm: 3 points between its ends, each side.
        assert_eq!(sides.holes, vec![0..1 + 16 + 6]);
        assert_eq!(sides.points.get(17), Some(&[50.0 + (5.0 - 0.05), 45.0]));
    }
}
