//! Where a plane touches a cylindrical wall, outside or a bore, and the frame a profile wraps
//! onto it in ([`solidcore::surface::cylinder_wall`]).

pub use solidcore::surface::cylinder_wall::WallFrame;
use solidcore_record::cell_grid_wall::{
    CylinderWall, SectorMaster, WallCell, WallCellPlan, WallDepth, WallSector,
};

/// The frame of the plane with unit `normal`, through the point `w` from a point of the axis
/// (unit direction `axis`), on the wall of radius `radius` ([`solidcore::surface::cylinder_wall::wall_frame`]);
/// `None` unless the plane is parallel to the axis and touches the wall. An exterior wall needs
/// the normal pointing away from the axis; a bore takes either side.
#[must_use]
pub fn wall_frame(
    normal: [f64; 3],
    w: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    convex: bool,
    tol: f64,
) -> Option<WallFrame> {
    solidcore::surface::cylinder_wall::wall_frame(normal, w, axis, radius, convex, tol)
}

/// The height of `p` above `o` along the unit direction `axis` ([`solidcore::surface::cylinder_wall::height_along`]).
#[must_use]
pub fn height_along(p: [f64; 3], o: [f64; 3], axis: [f64; 3]) -> f64 {
    solidcore::surface::cylinder_wall::height_along(p, o, axis)
}

/// The angle of `p` about the axis through `o`, from `radial` towards `tangent`
/// ([`solidcore::surface::cylinder_wall::angle_about`]).
#[must_use]
pub fn angle_about(
    p: [f64; 3],
    o: [f64; 3],
    axis: [f64; 3],
    radial: [f64; 3],
    tangent: [f64; 3],
) -> f64 {
    solidcore::surface::cylinder_wall::angle_about(p, o, axis, radial, tangent)
}

/// Whether the line from `a` to `b` runs along `axis`, refused for an `axis` that is no direction
/// ([`solidcore::surface::cylinder_wall::line_along_axis`]).
///
/// # Errors
/// When `axis` is zero or not finite.
pub fn line_along_axis(
    a: [f64; 3],
    b: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Result<bool, &'static str> {
    solidcore::surface::cylinder_wall::line_along_axis(a, b, axis, tol)
}

/// Whether the circle of `radius` with this frame is the wall's circle of radius `r` round the axis
/// ([`solidcore::surface::cylinder_wall::circle_round_axis`]).
#[must_use]
pub fn circle_round_axis(
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    radius: f64,
    o: [f64; 3],
    axis: [f64; 3],
    r: f64,
) -> bool {
    solidcore::surface::cylinder_wall::circle_round_axis(origin, x_axis, y_axis, radius, o, axis, r)
}

/// The cosine `[zc, p, q]` an ellipse across a wall unrolls to, `None` if it is not a plane's cut
/// across the wall ([`solidcore::surface::cylinder_wall::ellipse_on_wall`]).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn ellipse_on_wall(
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    radii: [f64; 2],
    o: [f64; 3],
    axis: [f64; 3],
    radial: [f64; 3],
    tangent: [f64; 3],
    r: f64,
) -> Option<[f64; 3]> {
    solidcore::surface::cylinder_wall::ellipse_on_wall(
        origin, x_axis, y_axis, radii, o, axis, radial, tangent, r,
    )
}

/// The box `[x_low, x_high, y_low, y_high]` round an unrolled cosine
/// ([`solidcore::surface::cylinder_wall::wave_bounds`]).
#[must_use]
pub fn wave_bounds(xa: f64, xb: f64, r: f64, zc: f64, p: f64, q: f64) -> [f64; 4] {
    solidcore::surface::cylinder_wall::wave_bounds(xa, xb, r, zc, p, q)
}

/// The whole-turn cylinder wall that is face `face` (record order, by `order`) of `body`, outside
/// or bore, measured to the length tolerance `tol`
/// ([`solidcore::query::cylinder_wall::cylinder_wall`]), as the record's wall. The inner `Err` is
/// the kernel's refusal in its words: the face is not a cylinder, is a part of a turn, has
/// openings or is split.
///
/// # Errors
/// [`crate::Error::Argument`] for a face index past the faces; those of the session.
pub fn wall_of_face(
    body: &crate::body::Body,
    order: &crate::order::Order,
    face: usize,
    tol: f64,
) -> crate::Result<Result<CylinderWall, String>> {
    let id = crate::order::face(order, face)?;
    let wall = crate::session::read_body("cylinder_wall", body, |k, b| {
        Ok(Some(solidcore::query::cylinder_wall::cylinder_wall(
            k, b, id, tol,
        )))
    })?;
    match wall {
        Some(Ok(w)) => Ok(Ok(CylinderWall {
            axis_point: w.axis_point,
            axis: w.axis,
            x_dir: w.x_dir,
            tangent: w.tangent,
            radius: w.radius,
            convex: w.convex,
            z_lo: w.z_lo,
            z_hi: w.z_hi,
            facing_radius: w.facing_radius,
            open_lo: w.open_lo,
            open_hi: w.open_hi,
            tol: w.tol,
        })),
        Some(Err(e)) => Ok(Err(e.0)),
        None => Err(crate::Error::Exception),
    }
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
/// ([`solidcore::surface::cylinder_wall::frame_sign`]).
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
    solidcore::surface::cylinder_wall::frame_sign(wall.axis, wall.x_dir, wall.tangent)
        .map_err(|what| bad(what))
}

/// The point `p` on the unrolled `wall`: x the arc length from `x_dir` along `tangent`, in
/// `[0, 2 pi r)`, y the distance along the axis from `axis_point`
/// ([`solidcore::surface::cylinder_wall::unroll`]).
///
/// # Errors
/// In words: the wall is refused, `p` is not finite, or `p` lies on the axis.
pub fn unroll_point(wall: &CylinderWall, p: [f64; 3]) -> Result<[f64; 2], String> {
    check_wall(wall)?;
    if !p.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD) {
        return Err("the point must be finite and within a billion mm of the origin".into());
    }
    solidcore::surface::cylinder_wall::unroll(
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

/// The integer steps `[a, b]` with `a v1 + b v2 = (circumference, 0)`: how a lattice with the
/// steps `v1`, `v2` on an unrolled wall goes round it once; `None` when no whole steps do
/// ([`solidcore::surface::cylinder_wall::closing_steps`]).
///
/// # Errors
/// In words, when the steps are parallel.
pub fn closing_steps(
    v1: [f64; 2],
    v2: [f64; 2],
    circumference: f64,
) -> Result<Option<[i64; 2]>, String> {
    solidcore::surface::cylinder_wall::closing_steps(v1, v2, circumference)
        .map_err(|words| words.to_string())
}

/// The radii `(r_in, r_out)` of every sector, and the overlap `ov` past each surface the cut
/// leaves.
fn radii(wall: &CylinderWall, depth: WallDepth) -> Result<(f64, f64, f64), String> {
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
        WallDepth::Through => WallDepth::Through,
        WallDepth::Blind(d) => {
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
                Some(t) if (d - t).abs() <= tol => WallDepth::Through,
                _ => WallDepth::Blind(d),
            }
        }
    };
    let (r_in, r_out) = match (wall.convex, depth, wall.facing_radius) {
        (true, WallDepth::Through, None) => {
            return Err("the body has no bore under this wall; give a `depth`".into())
        }
        (false, WallDepth::Through, None) => {
            return Err("the body has no outside wall over this bore; give a `depth`".into());
        }
        (true, WallDepth::Through, Some(f)) => (f - ov, r + ov),
        (true, WallDepth::Blind(d), _) => (r - d, r + ov),
        (false, WallDepth::Through, Some(f)) => (r - ov, f + ov),
        (false, WallDepth::Blind(d), _) => (r - ov, r + d),
    };
    if !(r_in > 10.0 * tol && r_out > r_in) {
        return Err(format!(
            "the cells would reach the wall's axis (inner radius {}); give a smaller depth",
            mm(r_in)
        ));
    }
    Ok((r_in, r_out, ov))
}

/// The annular sectors that cut `cells` (rectangles of the unrolled `wall`, whole cells squares
/// of side `size`) into the wall to `depth`: one sector per cell, each a master shape placed by
/// a rotation about the axis and a shift along it. Whole cells take their numbers from `size`
/// itself, so their masters are bit-equal. The plan's `round` and `warnings` are the caller's.
/// With no cells nothing is cut and only the wall is checked.
///
/// # Errors
/// In words: a refused wall, a depth the wall cannot take, a cell that is not a rectangle along
/// the wall, or cells reaching an end of the wall that meets another face.
pub fn wall_sectors(
    wall: &CylinderWall,
    depth: WallDepth,
    size: f64,
    cells: &[WallCell],
) -> Result<WallCellPlan, String> {
    let sigma = check_wall(wall)?;
    let mut out = WallCellPlan::default();
    if cells.is_empty() {
        return Ok(out);
    }
    let r = wall.radius;
    let (r_in, r_out, ov) = radii(wall, depth)?;
    let mut keys: std::collections::HashMap<[u64; 4], u32> = std::collections::HashMap::new();
    for cell in cells {
        let [mut x0, mut z0, mut x1, mut z1] =
            solidcore::surface::cylinder_wall::box_of_lines(&cell.lines, cell.area, wall.tol)
                .ok_or_else(|| {
                    format!(
                        "internal: cell ({}, {}) is not a rectangle along the wall",
                        cell.i, cell.j
                    )
                })?;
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
            placement: solidcore::surface::cylinder_wall::turn_and_shift(
                wall.axis_point,
                wall.axis,
                turn,
                lo,
            ),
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

    /// A quarter turn round, 5 up: (0, 20, 5) on radius 20 unrolls to (10 pi, 5); a bore's
    /// tangent turns the other way, so the same point is three quarters round; a point on the
    /// axis and a hostile wall are refused in words.
    #[test]
    fn a_point_unrolls_to_its_arc_length_and_height() {
        let wall = tube();
        let [x, y] = unroll_point(&wall, [0.0, 20.0, 5.0]).unwrap();
        assert!((x - 10.0 * std::f64::consts::PI).abs() < 1e-9 && (y - 5.0).abs() < 1e-12);
        assert_eq!(unroll_point(&wall, [20.0, 0.0, 0.0]).unwrap(), [0.0, 0.0]);
        let bore = CylinderWall {
            tangent: [0.0, -1.0, 0.0],
            convex: false,
            ..wall
        };
        let [x, _] = unroll_point(&bore, [0.0, 20.0, 5.0]).unwrap();
        assert!((x - 30.0 * std::f64::consts::PI).abs() < 1e-9);
        assert_eq!(
            unroll_point(&wall, [0.0, 0.0, 3.0]).unwrap_err(),
            "the point is on the wall's axis"
        );
        assert!(unroll_point(&wall, [f64::NAN, 0.0, 0.0]).is_err());
        let bad = CylinderWall {
            radius: f64::NAN,
            ..wall
        };
        assert!(unroll_point(&bad, [0.0, 20.0, 5.0])
            .unwrap_err()
            .starts_with("the wall: "));
    }

    /// Steps 6.2 along x and y go 18 times round a wall 111.6 round; turned a quarter, the
    /// second step goes round, backwards; skew steps (2, 1) and (0, 2) close a wall 20 round by
    /// 10 and -5 steps and a wall 10 round by none; a wall 100 round is not a whole number of
    /// 6.2 steps; parallel steps are refused in words.
    #[test]
    fn a_lattice_goes_round_by_whole_steps_or_not_at_all() {
        let c = 18.0 * 6.2;
        assert_eq!(closing_steps([6.2, 0.0], [0.0, 6.2], c), Ok(Some([18, 0])));
        assert_eq!(
            closing_steps([0.0, 6.2], [-6.2, 0.0], c),
            Ok(Some([0, -18]))
        );
        // steps (2, 1) and (0, 2): 5 (2, 1) - 2.5 (0, 2) = (10, 0) is no whole step, twice it is
        assert_eq!(closing_steps([2.0, 1.0], [0.0, 2.0], 10.0), Ok(None));
        assert_eq!(
            closing_steps([2.0, 1.0], [0.0, 2.0], 20.0),
            Ok(Some([10, -5]))
        );
        assert_eq!(closing_steps([6.2, 0.0], [0.0, 6.2], 100.0), Ok(None));
        assert_eq!(
            closing_steps([1.0, 2.0], [2.0, 4.0], c),
            Err("the lattice's steps are parallel".to_string())
        );
    }

    fn square_cell(i: i64, x0: f64, z0: f64, s: f64) -> WallCell {
        let c = [[x0, z0], [x0 + s, z0], [x0 + s, z0 + s], [x0, z0 + s]];
        WallCell {
            i,
            j: 0,
            whole: true,
            center: [x0 + s / 2.0, z0 + s / 2.0],
            lines: (0..4).map(|k| [c[k], c[(k + 1) % 4]]).collect(),
            area: s * s,
        }
    }

    fn apply(m: &[[f64; 4]; 4], p: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }

    /// Two whole 4 mm cells through a tube (outside 20, bore 17: overlap 0.2 * 3 = 0.6) share one
    /// master: section [16.4, 20.6] x [0, 4], sweep 4 / 20. Each placement turns the master's
    /// start (angle 0, on x_dir) to the cell's start x0 / r and lifts it to the cell's z0.
    #[test]
    fn whole_cells_share_one_master_placed_at_each_cells_start() {
        let wall = tube();
        let cells = [
            square_cell(0, 10.0, 8.0, 4.0),
            square_cell(1, 16.0, 8.0, 4.0),
        ];
        let plan = wall_sectors(&wall, WallDepth::Through, 4.0, &cells).unwrap();
        assert_eq!(plan.masters.len(), 1);
        let m = &plan.masters[0];
        assert!((m.section_lo[0] - 16.4).abs() < 1e-12 && (m.section_hi[0] - 20.6).abs() < 1e-12);
        assert_eq!(
            (m.section_lo[1], m.section_hi[1], m.sweep),
            (0.0, 4.0, 4.0 / 20.0)
        );
        assert_eq!(plan.sectors.len(), 2);
        assert!((plan.open_area - 32.0).abs() < 1e-12);
        for (s, x0) in plan.sectors.iter().zip([10.0_f64, 16.0]) {
            let got = apply(&s.placement, [20.0, 0.0, 0.0]);
            let a = x0 / 20.0;
            let want = [20.0 * a.cos(), 20.0 * a.sin(), 8.0];
            assert!(
                (0..3).all(|k| (got[k] - want[k]).abs() < 1e-9),
                "{got:?} {want:?}"
            );
        }
    }

    /// A depth past the wall's 3 mm, a rod cut through with no bore, a cell that is not a
    /// rectangle, and a cell at a closed end are refused in words; no cells checks only the wall.
    #[test]
    fn what_the_wall_cannot_take_is_refused_in_words() {
        let wall = tube();
        let cells = [square_cell(0, 10.0, 8.0, 4.0)];
        let deep = wall_sectors(&wall, WallDepth::Blind(5.0), 4.0, &cells).unwrap_err();
        assert!(
            deep.starts_with("depth 5 is more than the wall's 3 mm"),
            "{deep}"
        );
        let rod = CylinderWall {
            facing_radius: None,
            ..wall
        };
        let no_bore = wall_sectors(&rod, WallDepth::Through, 4.0, &cells).unwrap_err();
        assert_eq!(
            no_bore,
            "the body has no bore under this wall; give a `depth`"
        );
        let mut skew = square_cell(0, 10.0, 8.0, 4.0);
        skew.lines[0][1] = [14.0, 9.0];
        assert!(wall_sectors(&wall, WallDepth::Through, 4.0, &[skew])
            .unwrap_err()
            .contains("not a rectangle"));
        let closed = CylinderWall {
            open_lo: false,
            ..wall
        };
        let mut at_end = square_cell(0, 10.0, 0.0, 4.0);
        at_end.whole = false;
        assert!(wall_sectors(&closed, WallDepth::Through, 4.0, &[at_end])
            .unwrap_err()
            .starts_with("cells reach the wall's end"));
        assert_eq!(
            wall_sectors(&wall, WallDepth::Through, 4.0, &[]).unwrap(),
            WallCellPlan::default()
        );
        let bad = CylinderWall { tol: 0.0, ..wall };
        assert!(wall_sectors(&bad, WallDepth::Through, 4.0, &[]).is_err());
    }

    /// A rod (radius 5, height 10) has one outside wall and no facing wall; its caps are refused
    /// in words, and a face index past the faces is an argument error.
    #[test]
    fn a_rod_reads_as_an_outside_wall_and_its_caps_are_refused() {
        let rod = crate::body::make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        let (record, order) = rod.to_record().unwrap();
        let mut walls = 0;
        for face in 0..record.faces.len() {
            match wall_of_face(&rod, &order, face, 1e-6).unwrap() {
                Ok(w) => {
                    walls += 1;
                    assert!((w.radius - 5.0).abs() < 1e-9 && w.convex);
                    assert!(((w.z_hi - w.z_lo).abs() - 10.0).abs() < 1e-9);
                    assert_eq!(w.facing_radius, None);
                }
                Err(words) => assert!(!words.is_empty()),
            }
        }
        assert_eq!(walls, 1);
        assert!(wall_of_face(&rod, &order, record.faces.len(), 1e-6).is_err());
    }

    #[test]
    fn an_outside_wall_and_a_bore_wrap_the_same_way_about_their_own_normals() {
        let z = [0.0, 0.0, 1.0];
        let outside = wall_frame([0.0, 1.0, 0.0], [0.0, 10.0, 0.0], z, 10.0, true, 1e-8).unwrap();
        assert_eq!(outside.radial, [0.0, 1.0, 0.0]);
        assert_eq!(outside.tangent, [-1.0, 0.0, 0.0]);
        // A bore takes the normal either way; the contact line is the same.
        for n in [1.0, -1.0] {
            let bore = wall_frame([0.0, n, 0.0], [0.0, 8.0, 0.0], z, 8.0, false, 1e-8).unwrap();
            assert_eq!(bore.radial, [0.0, 1.0, 0.0]);
            assert_eq!(bore.tangent, [1.0, 0.0, 0.0]);
        }
    }

    #[test]
    fn a_plane_that_does_not_touch_or_leans_has_no_frame() {
        let z = [0.0, 0.0, 1.0];
        // The wrong side of an outside wall, a plane clear of the wall, a plane across the axis.
        assert!(wall_frame([0.0, 1.0, 0.0], [0.0, -10.0, 0.0], z, 10.0, true, 1e-8).is_none());
        assert!(wall_frame([0.0, 1.0, 0.0], [0.0, 9.0, 0.0], z, 10.0, true, 1e-8).is_none());
        assert!(wall_frame([0.0, 0.0, 1.0], [0.0, 0.0, 10.0], z, 10.0, false, 1e-8).is_none());
    }
}
