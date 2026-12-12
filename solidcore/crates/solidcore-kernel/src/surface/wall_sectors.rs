//! The annular sectors that cut the cells of a grid into a whole-turn cylinder wall, outside or
//! bore, from plain numbers: the wall ([`CylinderWall`]) is unrolled to a strip (x the arc length
//! from the wall's angle zero along its tangent, y along the axis, [`unroll_point`]), and each
//! rectangle of the strip becomes a master shape (a rectangle `[r_in, r_out] x [0, h]` in a plane
//! through the axis, revolved about the axis) placed by a rotation about the axis and a shift
//! along it ([`wall_sectors`]).
#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards

use crate::query::cylinder_wall::CylinderWall;

/// A cell of a grid on the unrolled wall: a rectangle along the wall.
#[derive(Clone, Debug, PartialEq)]
pub struct WallCell {
    /// The cell's lattice index along the first step.
    pub i: i64,
    /// The cell's lattice index along the second step.
    pub j: i64,
    /// Whether the cell is whole: a square of the grid's size about `center`.
    pub whole: bool,
    /// The cell's centre on the unrolled wall.
    pub center: [f64; 2],
    /// The cell's outline, each line from its start to its end.
    pub lines: Vec<[[f64; 2]; 2]>,
    /// The cell's area.
    pub area: f64,
}

/// A sector's shape: the rectangle `section_lo`..`section_hi` (radius, height) in the plane
/// through `plane_origin` with the axes `plane_x` (radial) and `plane_y` (the wall's axis),
/// revolved about `plane_y` by `sweep`.
#[derive(Clone, Debug, PartialEq)]
pub struct SectorMaster {
    /// A point of the wall's axis.
    pub plane_origin: [f64; 3],
    /// The wall's angle zero, square to the axis.
    pub plane_x: [f64; 3],
    /// The wall's axis.
    pub plane_y: [f64; 3],
    /// The section's inner radius and lower height.
    pub section_lo: [f64; 2],
    /// The section's outer radius and upper height.
    pub section_hi: [f64; 2],
    /// The angle the section is revolved by (radians).
    pub sweep: f64,
}

/// One cell's sector: a master, placed.
#[derive(Clone, Debug, PartialEq)]
pub struct WallSector {
    /// The index of the sector's master.
    pub master: u32,
    /// The rigid motion that places the master: a turn about the axis and a shift along it.
    pub placement: [[f64; 4]; 4],
    /// The cell's lattice index along the first step.
    pub i: i64,
    /// The cell's lattice index along the second step.
    pub j: i64,
}

/// The sectors of a grid's cells on a wall.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WallSectors {
    /// The distinct shapes.
    pub masters: Vec<SectorMaster>,
    /// One sector per cell.
    pub sectors: Vec<WallSector>,
    /// The cells' area on the unrolled wall.
    pub open_area: f64,
}

/// The direction a sector master's revolve turns in: `1.0` when a positive sweep turns the
/// section plane's x axis towards `plane_y x plane_x` (right-handed about `plane_y`). Every
/// sector's placement follows this one constant.
pub const REVOLVE_SIGN: f64 = 1.0;

/// The farthest a wall's numbers and a point may lie from the origin (mm).
const MAX_COORD: f64 = 1e9;

/// A length for a message: at most three decimals, trailing zeros dropped.
fn mm(v: f64) -> String {
    let s = format!("{v:.3}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// Checks a wall read from outside, returning the sign of its tangent: `1.0` when x grows
/// right-handed about the axis, `-1.0` when it grows the other way
/// ([`super::cylinder_wall::frame_sign`]).
fn check_wall(wall: &CylinderWall) -> Result<f64, String> {
    let bad = |what: &str| format!("the wall: {what}");
    let vectors = [wall.axis_point, wall.axis, wall.x_dir, wall.tangent];
    if !vectors
        .iter()
        .flatten()
        .all(|v| v.is_finite() && v.abs() <= MAX_COORD)
    {
        return Err(bad("a point or direction is not finite"));
    }
    if !(wall.tol.is_finite() && wall.tol > 0.0 && wall.tol < 1.0) {
        return Err(bad("the tolerance must be a small positive length"));
    }
    if !(wall.radius.is_finite() && wall.radius > 0.0 && wall.radius <= MAX_COORD) {
        return Err(bad(
            "the radius must be a positive length up to a billion mm",
        ));
    }
    if !(wall.z_lo.is_finite()
        && wall.z_hi.is_finite()
        && wall.z_lo.abs() <= MAX_COORD
        && wall.z_hi.abs() <= MAX_COORD
        && wall.z_hi - wall.z_lo > wall.tol)
    {
        return Err(bad("its ends must be finite, the upper above the lower"));
    }
    if let Some(f) = wall.facing_radius {
        if !(f.is_finite() && f > 0.0 && f <= MAX_COORD) {
            return Err(bad("the facing radius must be a positive length"));
        }
    }
    super::cylinder_wall::frame_sign(wall.axis, wall.x_dir, wall.tangent).map_err(bad)
}

/// The point `p` on the unrolled `wall`: x the arc length from `x_dir` along `tangent`, in
/// `[0, 2 pi r)`, y the distance along the axis from `axis_point`
/// ([`super::cylinder_wall::unroll`]).
///
/// # Errors
/// In words: the wall is refused, `p` is not finite, or `p` lies on the axis.
pub fn unroll_point(wall: &CylinderWall, p: [f64; 3]) -> Result<[f64; 2], String> {
    check_wall(wall)?;
    if !p.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD) {
        return Err("the point must be finite and within a billion mm of the origin".into());
    }
    super::cylinder_wall::unroll(
        p,
        wall.axis_point,
        wall.axis,
        wall.x_dir,
        wall.tangent,
        wall.radius,
        wall.tol,
    )
    .ok_or_else(|| "the point is on the wall's axis".to_string())
}

/// The radii `(r_in, r_out)` of every sector, and the overlap `ov` past each surface the cut
/// leaves.
fn radii(wall: &CylinderWall, depth: Option<f64>) -> Result<(f64, f64, f64), String> {
    let (r, tol) = (wall.radius, wall.tol);
    if let Some(f) = wall.facing_radius {
        if (wall.convex && f >= r - tol) || (!wall.convex && f <= r + tol) {
            return Err(format!(
                "internal: the facing surface at radius {} is on the wrong side of the wall at {}",
                mm(f),
                mm(r)
            ));
        }
    }
    let thickness = wall.facing_radius.map(|f| (f - r).abs());
    let ov = (0.2 * thickness.unwrap_or(r)).clamp(0.1, 2.0);
    let depth = match depth {
        None => None,
        Some(d) => {
            if !(d.is_finite() && d > 0.0) {
                return Err(format!("the depth must be a positive length, not {d}"));
            }
            match thickness {
                Some(t) if d > t + tol => {
                    return Err(format!(
                        "depth {} is more than the wall's {} mm; leave depth out to cut through",
                        mm(d),
                        mm(t)
                    ));
                }
                Some(t) if (d - t).abs() <= tol => None,
                _ => Some(d),
            }
        }
    };
    let (r_in, r_out) = match (wall.convex, depth, wall.facing_radius) {
        (true, None, None) => {
            return Err("the body has no bore under this wall; give a `depth`".into())
        }
        (false, None, None) => {
            return Err("the body has no outside wall over this bore; give a `depth`".into());
        }
        (true, None, Some(f)) => (f - ov, r + ov),
        (true, Some(d), _) => (r - d, r + ov),
        (false, None, Some(f)) => (r - ov, f + ov),
        (false, Some(d), _) => (r - ov, r + d),
    };
    if !(r_in > 10.0 * tol && r_out > r_in) {
        return Err(format!(
            "the cells would reach the wall's axis (inner radius {}); give a smaller depth",
            mm(r_in)
        ));
    }
    Ok((r_in, r_out, ov))
}

/// Whether cells can be cut into `wall` to `depth` (`None` cuts through), asked before any cell
/// is known: the wall is checked, then the radii the sectors would take.
///
/// # Errors
/// In words: a refused wall, or a depth the wall cannot take (not a positive length, more than
/// the wall, through a wall with nothing behind it, or down to the axis).
pub fn check_depth(wall: &CylinderWall, depth: Option<f64>) -> Result<(), String> {
    check_wall(wall)?;
    radii(wall, depth).map(|_| ())
}

/// The annular sectors that cut `cells` (rectangles of the unrolled `wall`, whole cells squares
/// of side `size`) into the wall to `depth` (`None` cuts through): one sector per cell, each a master shape placed by
/// a rotation about the axis and a shift along it. Whole cells take their numbers from `size`
/// itself, so their masters are bit-equal.
/// With no cells nothing is cut and only the wall is checked.
///
/// # Errors
/// In words: a refused wall, a depth the wall cannot take, a cell that is not a rectangle along
/// the wall, or cells reaching an end of the wall that meets another face.
pub fn wall_sectors(
    wall: &CylinderWall,
    depth: Option<f64>,
    size: f64,
    cells: &[WallCell],
) -> Result<WallSectors, String> {
    let sigma = check_wall(wall)?;
    let mut out = WallSectors::default();
    if cells.is_empty() {
        return Ok(out);
    }
    let r = wall.radius;
    let (r_in, r_out, ov) = radii(wall, depth)?;
    let mut keys: std::collections::HashMap<[u64; 4], u32> = std::collections::HashMap::new();
    for cell in cells {
        let [mut x0, mut z0, mut x1, mut z1] =
            super::cylinder_wall::box_of_lines(&cell.lines, cell.area, wall.tol).ok_or_else(
                || {
                    format!(
                        "internal: cell ({}, {}) is not a rectangle along the wall",
                        cell.i, cell.j
                    )
                },
            )?;
        if cell.whole {
            let h = size / 2.0;
            (x0, x1, z0, z1) = (
                cell.center[0] - h,
                cell.center[0] - h + size,
                cell.center[1] - h,
                cell.center[1] - h + size,
            );
        }
        let closed_end = || {
            "cells reach the wall's end where it meets another face; use clip: whole or a margin"
                .to_string()
        };
        let (mut lo, mut hi) = (z0, z1);
        let mut pushed = false;
        if (z0 - wall.z_lo).abs() <= wall.tol {
            if !wall.open_lo {
                return Err(closed_end());
            }
            lo = wall.z_lo - ov;
            pushed = true;
        }
        if (z1 - wall.z_hi).abs() <= wall.tol {
            if !wall.open_hi {
                return Err(closed_end());
            }
            hi = wall.z_hi + ov;
            pushed = true;
        }
        let sweep = (if cell.whole { size } else { x1 - x0 }) / r;
        let height = if cell.whole && !pushed { size } else { hi - lo };
        let key = [
            sweep.to_bits(),
            height.to_bits(),
            r_in.to_bits(),
            r_out.to_bits(),
        ];
        let master = if let Some(&m) = keys.get(&key) {
            m
        } else {
            let m = u32::try_from(out.masters.len()).map_err(|_| "too many cells".to_string())?;
            out.masters.push(SectorMaster {
                plane_origin: wall.axis_point,
                plane_x: wall.x_dir,
                plane_y: wall.axis,
                section_lo: [r_in, 0.0],
                section_hi: [r_out, height],
                sweep,
            });
            keys.insert(key, m);
            m
        };
        // The master spans angles REVOLVE_SIGN * [0, sweep] (right-handed about the axis); the
        // cell spans sigma * [x0 / r, x1 / r].
        let start = x0 / r;
        let turn = if REVOLVE_SIGN * sigma > 0.0 {
            sigma * start
        } else {
            sigma * (start + sweep)
        };
        out.sectors.push(WallSector {
            master,
            placement: super::cylinder_wall::turn_and_shift(wall.axis_point, wall.axis, turn, lo),
            i: cell.i,
            j: cell.j,
        });
        out.open_area += cell.area;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tube of outside radius 20 and bore 17, 30 long along z.
    fn tube() -> CylinderWall {
        CylinderWall {
            axis_point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            x_dir: [1.0, 0.0, 0.0],
            tangent: [0.0, 1.0, 0.0],
            radius: 20.0,
            convex: true,
            z_lo: 0.0,
            z_hi: 30.0,
            facing_radius: Some(17.0),
            open_lo: true,
            open_hi: true,
            tol: 1e-6,
        }
    }

    fn square_cell(x0: f64, z0: f64, s: f64, whole: bool) -> WallCell {
        let c = [[x0, z0], [x0 + s, z0], [x0 + s, z0 + s], [x0, z0 + s]];
        WallCell {
            i: 0,
            j: 0,
            whole,
            center: [x0 + s / 2.0, z0 + s / 2.0],
            lines: (0..4).map(|k| [c[k], c[(k + 1) % 4]]).collect(),
            area: s * s,
        }
    }

    /// A quarter turn round, 5 up: (0, 20, 5) on radius 20 is at (10 pi, 5); the wall's angle
    /// zero is at 0; the axis has no angle; a wall with no radius is refused.
    #[test]
    fn a_point_unrolls_to_its_arc_length_and_height() {
        let [x, y] = unroll_point(&tube(), [0.0, 20.0, 5.0]).unwrap();
        assert!((x - 10.0 * std::f64::consts::PI).abs() < 1e-9 && (y - 5.0).abs() < 1e-12);
        assert_eq!(unroll_point(&tube(), [20.0, 0.0, 0.0]).unwrap(), [0.0, 0.0]);
        assert_eq!(
            unroll_point(&tube(), [0.0, 0.0, 3.0]).unwrap_err(),
            "the point is on the wall's axis"
        );
        let bad = CylinderWall {
            radius: f64::NAN,
            ..tube()
        };
        assert!(unroll_point(&bad, [0.0, 20.0, 5.0])
            .unwrap_err()
            .starts_with("the wall: "));
    }

    /// Through the 3 mm wall the overlap is 0.2 * 3 = 0.6: radii 17 - 0.6 and 20 + 0.6. Cut
    /// 1.5 deep: 20 - 1.5 and 20.6. A whole 4 mm cell sweeps 4 / 20 and is 4 high; a clipped
    /// cell at the open lower end reaches the overlap past it, so it is 4.6 high from -0.6.
    #[test]
    fn a_cell_is_a_sector_through_the_wall_or_to_a_depth() {
        let cells = [square_cell(10.0, 8.0, 4.0, true)];
        let through = wall_sectors(&tube(), None, 4.0, &cells).unwrap();
        let m = &through.masters[0];
        assert!((m.section_lo[0] - 16.4).abs() < 1e-12 && (m.section_hi[0] - 20.6).abs() < 1e-12);
        assert_eq!(
            (m.section_lo[1], m.section_hi[1], m.sweep),
            (0.0, 4.0, 4.0 / 20.0)
        );
        assert!((through.sectors[0].placement[2][3] - 8.0).abs() < 1e-12);
        let blind = wall_sectors(&tube(), Some(1.5), 4.0, &cells).unwrap();
        assert!((blind.masters[0].section_lo[0] - 18.5).abs() < 1e-12);
        assert!((blind.masters[0].section_hi[0] - 20.6).abs() < 1e-12);
        // the wall's thickness is through
        assert_eq!(wall_sectors(&tube(), Some(3.0), 4.0, &cells), Ok(through));
        let at_end = [square_cell(10.0, 0.0, 4.0, false)];
        let open = wall_sectors(&tube(), None, 4.0, &at_end).unwrap();
        assert!((open.masters[0].section_hi[1] - 4.6).abs() < 1e-12);
        assert!((open.sectors[0].placement[2][3] + 0.6).abs() < 1e-12);
    }

    fn apply(m: &[[f64; 4]; 4], p: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }

    /// Two whole 4 mm cells through the tube share one master. Each placement turns the master's
    /// start (angle 0, on `x_dir`, radius 20) to the cell's start angle x0 / r and lifts it to
    /// the cell's z0: the point 20 (cos, sin)(x0 / 20) at height 8.
    #[test]
    fn whole_cells_share_one_master_placed_at_each_cells_start() {
        let mut cells = [
            square_cell(10.0, 8.0, 4.0, true),
            square_cell(16.0, 8.0, 4.0, true),
        ];
        cells[1].i = 1;
        let cut = wall_sectors(&tube(), None, 4.0, &cells).unwrap();
        assert_eq!((cut.masters.len(), cut.sectors.len()), (1, 2));
        assert!((cut.open_area - 32.0).abs() < 1e-12);
        for (s, x0) in cut.sectors.iter().zip([10.0_f64, 16.0]) {
            let got = apply(&s.placement, [20.0, 0.0, 0.0]);
            let a = x0 / 20.0;
            let want = [
                20.0 * crate::math::det::cos(a),
                20.0 * crate::math::det::sin(a),
                8.0,
            ];
            assert!(
                (0..3).all(|k| (got[k] - want[k]).abs() < 1e-9),
                "{got:?} {want:?}"
            );
        }
    }

    /// A depth past the wall, a rod cut through, a depth to the rod's axis, a cell at a closed
    /// end and a wall with no tolerance are refused in words; no cells is no sectors.
    #[test]
    fn what_the_wall_cannot_take_is_refused_in_words() {
        let cells = [square_cell(10.0, 8.0, 4.0, true)];
        let deep = wall_sectors(&tube(), Some(5.0), 4.0, &cells).unwrap_err();
        assert!(
            deep.starts_with("depth 5 is more than the wall's 3 mm"),
            "{deep}"
        );
        let rod = CylinderWall {
            facing_radius: None,
            ..tube()
        };
        assert_eq!(
            wall_sectors(&rod, None, 4.0, &cells).unwrap_err(),
            "the body has no bore under this wall; give a `depth`"
        );
        assert!(wall_sectors(&rod, Some(20.0), 4.0, &cells)
            .unwrap_err()
            .starts_with("the cells would reach the wall's axis"));
        let closed = CylinderWall {
            open_lo: false,
            ..tube()
        };
        let at_end = [square_cell(10.0, 0.0, 4.0, false)];
        assert!(wall_sectors(&closed, None, 4.0, &at_end)
            .unwrap_err()
            .starts_with("cells reach the wall's end"));
        assert_eq!(
            wall_sectors(&tube(), None, 4.0, &[]),
            Ok(WallSectors::default())
        );
        let bad = CylinderWall { tol: 0.0, ..tube() };
        assert!(wall_sectors(&bad, None, 4.0, &[]).is_err());
    }

    /// The depth is refused before any cell is known, in the words the sectors would give. The
    /// tube's wall is 20 - 17 = 3 mm: a depth of 5 is more than it, a depth of 3 or less and a
    /// cut through are taken. A rod has nothing behind its wall, so a cut through it is refused
    /// and a depth of 20, its radius, reaches the axis (inner radius 20 - 20 = 0).
    #[test]
    fn a_depth_the_wall_cannot_take_is_refused_without_cells() {
        assert_eq!(
            check_depth(&tube(), Some(5.0)).unwrap_err(),
            "depth 5 is more than the wall's 3 mm; leave depth out to cut through"
        );
        for d in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                check_depth(&tube(), Some(d))
                    .unwrap_err()
                    .starts_with("the depth must be a positive length, not "),
                "{d}"
            );
        }
        assert_eq!(check_depth(&tube(), None), Ok(()));
        assert_eq!(check_depth(&tube(), Some(3.0)), Ok(()));
        assert_eq!(check_depth(&tube(), Some(1.0)), Ok(()));
        let rod = CylinderWall {
            facing_radius: None,
            ..tube()
        };
        assert_eq!(
            check_depth(&rod, None).unwrap_err(),
            "the body has no bore under this wall; give a `depth`"
        );
        assert!(check_depth(&rod, Some(20.0))
            .unwrap_err()
            .starts_with("the cells would reach the wall's axis (inner radius 0)"));
        assert_eq!(check_depth(&rod, Some(2.0)), Ok(()));
        let bad = CylinderWall { tol: 0.0, ..tube() };
        assert!(check_depth(&bad, None).is_err());
    }
}
