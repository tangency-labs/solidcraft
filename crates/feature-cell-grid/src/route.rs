//! The cell grid as the rest of SolidCraft calls it: the crate's planner, a refusal as
//! [`solidcraft_kernel::KernelError::Invalid`] with the planner's words.

use crate::api::CellGridLimits;
use crate::data::{CellGridPlan, CellGridSpec, GridCell, SketchCell};
use crate::{CellGridError, MAX_COORD, MAX_SIDES, MAX_SNAP_INSET, MIN_SIZE, cell_center};
use crate::{CellKind, CellShape};
use cad_geom::det::DetMath;
use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::api::record::cell_grid_wall::{CylinderWall, WallCell, WallCellPlan, WallDepth};
use std::f64::consts::{FRAC_PI_2, TAU};

use solidcraft_kernel::{KernelError, Result};

/// The ranges a cell grid's spec is taken in.
pub const CELL_GRID_LIMITS: CellGridLimits = CellGridLimits { min_size: MIN_SIZE, max_sides: MAX_SIDES, max_snap_inset: MAX_SNAP_INSET };

/// The planner's refusal, its words whole.
fn refused(e: CellGridError) -> KernelError {
    KernelError::Invalid(e.to_string())
}

/// The grid a new cell grid starts from.
pub fn default_cell_grid() -> CellGridSpec {
    CellGridSpec::default()
}

/// The cells of the grid `spec` over `field` (nested closed loops: a field, a keep-out inside it,
/// and so on). A refusal is [`solidcraft_kernel::KernelError::Invalid`] with the planner's words.
pub fn plan_cell_grid(field: &[Loop2], spec: &CellGridSpec) -> Result<CellGridPlan> {
    crate::plan(field, spec).map_err(refused)
}

/// The cells of a grid of the sketched cell `cell` over `field`, nested as for [`plan_cell_grid`].
/// A refusal is [`solidcraft_kernel::KernelError::Invalid`] with the planner's words.
pub fn plan_sketch_cell_grid(field: &[Loop2], cell: &SketchCell, spec: &CellGridSpec) -> Result<CellGridPlan> {
    crate::plan_sketch(field, cell, spec).map_err(refused)
}

/// The opening of `cell` as regions. A refusal is [`solidcraft_kernel::KernelError::Invalid`] with the
/// planner's words.
pub fn cell_regions(cell: &GridCell) -> Result<Vec<Region2>> {
    cell.regions().map_err(refused)
}

/// How far from a multiple of 90 degrees (radians) an angle may be and still count as one.
const QUARTER_TOL: f64 = 1e-12;
/// How far the search for the lattice's closing period looks, in steps each way.
const PERIOD_SEARCH: i64 = 12;

/// The kernel's refusal of a wall, a point or a depth, as the planner words a refused parameter.
fn wall_refused(e: KernelError) -> KernelError {
    match e {
        KernelError::Invalid(words) => refused(CellGridError::Parameter(words)),
        other => other,
    }
}

/// The integer steps `(a, b)` with `a v1 + b v2 = (circumference, 0)`, where `v1`, `v2` are the
/// lattice's steps: the centre differences of cells `(1, 0)` and `(0, 1)` from `(0, 0)` (for
/// triangles `(2, 0)` and `(1, 1)`, which keep a cell's orientation), turned by the grid's angle.
/// The anchor does not enter. The steps are the planner's; solving them round the wall is the
/// kernel's ([`solidcraft_kernel::wall_closing_steps`]).
///
/// # Errors
///
/// [`CellGridError::Parameter`] for a refused parameter or a circumference that is not a positive
/// length up to [`MAX_COORD`]; [`CellGridError::Layout`] when the lattice does not go round
/// evenly (to within `1e-9` of the circumference), naming the two nearest sizes that do.
pub fn closing_steps(spec: &CellGridSpec, circumference: f64) -> std::result::Result<(i64, i64), CellGridError> {
    let c = circumference;
    if !(c.is_finite() && c > 0.0 && c <= MAX_COORD) {
        return Err(CellGridError::Parameter(format!("the wall's circumference must be a positive length up to {MAX_COORD} mm, not {c}")));
    }
    let (v1, v2) = wall_steps(spec)?;
    // the kernel's refusal (parallel steps) is a refused parameter in the planner's words
    let words = |e: KernelError| match e {
        KernelError::Invalid(words) => CellGridError::Parameter(words),
        other => CellGridError::Parameter(other.to_string()),
    };
    if let Some([a, b]) = solidcraft_kernel::wall_closing_steps([v1.x, v1.y], [v2.x, v2.y], c).map_err(words)? {
        return Ok((a, b));
    }
    Err(not_closing(spec, c, v1, v2))
}

/// The lattice's two steps (see [`closing_steps`]), measured with the anchor at the origin so a
/// far anchor costs no precision.
fn wall_steps(spec: &CellGridSpec) -> std::result::Result<(Vec2, Vec2), CellGridError> {
    let base = CellGridSpec { anchor: Vec2::ZERO, ..*spec };
    let ((i1, j1), (i2, j2)) = if spec.shape == CellShape::Triangle { ((2, 0), (1, 1)) } else { ((1, 0), (0, 1)) };
    let o = cell_center(&base, 0, 0)?;
    Ok((cell_center(&base, i1, j1)? - o, cell_center(&base, i2, j2)? - o))
}

/// The refusal of a grid that does not go round a wall of circumference `c`: the two nearest
/// sizes that do, with the same web, when the lattice closes along x at all.
fn not_closing(spec: &CellGridSpec, c: f64, v1: Vec2, v2: Vec2) -> CellGridError {
    let shape = match spec.shape {
        CellShape::Hexagon => "hexagon",
        CellShape::Square => "square",
        CellShape::Triangle => "triangle",
        CellShape::Circle => "circle",
        CellShape::Polygon => "polygon",
        CellShape::Voronoi => "voronoi",
    };
    let pitch = spec.lattice().map_or(spec.size + spec.web, |l| l.p);
    let lead = format!(
        "{shape} cells of size {} and web {} (pitch {}) do not go round evenly: the wall is {c:.2} mm round",
        mm(spec.size),
        mm(spec.web),
        mm(pitch)
    );
    // The shortest lattice translation along x (the period round the wall) and the least x step
    // between columns, both found among small step combinations.
    let scale = v1.x.det_hypot(v1.y).max(v2.x.det_hypot(v2.y));
    let mut period = f64::INFINITY;
    let mut column = f64::INFINITY;
    for a in -PERIOD_SEARCH..=PERIOD_SEARCH {
        for b in -PERIOD_SEARCH..=PERIOD_SEARCH {
            let w = v1 * a as f64 + v2 * b as f64;
            if w.x > 1e-9 * scale {
                column = column.min(w.x);
                if w.y.abs() <= 1e-9 * scale {
                    period = period.min(w.x);
                }
            }
        }
    }
    if !(period.is_finite() && column.is_finite()) {
        return CellGridError::Layout(format!("{lead}; at this angle the lattice never closes round it"));
    }
    // The period scales with the pitch for every shape but the polygon, whose pitch is not
    // the size plus the web.
    if spec.shape == CellShape::Polygon {
        return CellGridError::Layout(format!("{lead}; choose a size whose period divides it"));
    }
    let per_period = (period / column).round().max(1.0);
    let n_lo = (c / period).floor();
    let mut fits = Vec::new();
    for n in [n_lo, n_lo + 1.0] {
        let size = pitch * (c / n) / period - spec.web;
        if n >= 1.0 && size.is_finite() && size >= MIN_SIZE {
            fits.push((size, n * per_period));
        }
    }
    match fits.as_slice() {
        [(s1, n1), (s2, n2)] => CellGridError::Layout(format!("{lead}; size {s1:.3} closes with {n1} cells, {s2:.3} with {n2}")),
        [(s1, n1)] => CellGridError::Layout(format!("{lead}; size {s1:.3} closes with {n1} cells")),
        _ => CellGridError::Layout(format!("{lead}; no size closes with this web")),
    }
}

/// A length for a message: at most three decimals, trailing zeros dropped.
fn mm(v: f64) -> String {
    let s = format!("{v:.3}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// The point `p` of the body's space on the unrolled `wall`: x the arc length from the wall's
/// angle zero, in `[0, 2 pi r)`, y the distance along the axis; the kernel's
/// ([`solidcraft_kernel::unroll_wall_point`]). A refused wall or point is
/// [`solidcraft_kernel::KernelError::Invalid`].
pub fn unroll_wall_point(wall: &CylinderWall, p: Vec3) -> Result<Vec2> {
    let [x, y] = solidcraft_kernel::unroll_wall_point(wall, [p.x, p.y, p.z]).map_err(wall_refused)?;
    Ok(Vec2::new(x, y))
}

/// The anchor a grid on `wall` gets when none is given: half a pitch round from the wall's angle
/// zero, at mid-height. The wall's seam then lies mid-web, half a web from every cell. A refused
/// wall or parameter is [`solidcraft_kernel::KernelError::Invalid`].
pub fn default_wall_anchor(wall: &CylinderWall, spec: &CellGridSpec) -> Result<Vec2> {
    // no cells: the kernel only checks the wall
    solidcraft_kernel::wall_sectors(wall, WallDepth::Through, spec.size, &[]).map_err(wall_refused)?;
    let pitch = spec.lattice().map_err(refused)?.p;
    Ok(Vec2::new(pitch / 2.0, (wall.z_lo + wall.z_hi) / 2.0))
}

/// The cells of the grid `spec` on `wall`, cut to `depth`: the wall is unrolled to a strip one
/// circumference long, the strip is planned by the flat planner ([`crate::plan`]), one copy of
/// each cell round the wall is kept (the run of columns centred on half the circumference,
/// decided on the integer indices), and the kernel turns the kept cells into annular sectors
/// ([`solidcraft_kernel::wall_sectors`]). `spec.anchor` is a point of the unrolled wall
/// ([`unroll_wall_point`], [`default_wall_anchor`]). Only square cells at a multiple of 90
/// degrees become sectors yet. A refusal is [`solidcraft_kernel::KernelError::Invalid`] with the
/// planner's or the kernel's words.
pub fn plan_wall_cell_grid(wall: &CylinderWall, spec: &CellGridSpec, depth: WallDepth) -> Result<WallCellPlan> {
    // the wall first, as the kernel checks it
    solidcraft_kernel::wall_sectors(wall, depth, spec.size, &[]).map_err(wall_refused)?;
    spec.validate().map_err(refused)?;
    let quarter = spec.angle / FRAC_PI_2;
    if spec.shape != CellShape::Square || !((quarter - quarter.round()).abs() * FRAC_PI_2 <= QUARTER_TOL) {
        return Err(refused(CellGridError::Parameter("on a cylinder wall only square cells at 0° or 90° are supported yet".into())));
    }
    let c = TAU * wall.radius;
    let (a, b) = closing_steps(spec, c).map_err(refused)?;
    // the depth before any cell: a grid that keeps none still refuses a depth the wall cannot take
    solidcraft_kernel::wall_takes_depth(wall, depth).map_err(wall_refused)?;
    let (v1, v2) = wall_steps(spec).map_err(refused)?;
    // The run of indices that goes round once: along i when the wall's x follows i, else along j.
    let (along_i, period, step) = match (a, b) {
        (a, 0) if a != 0 => (true, a.abs(), v1.x),
        (0, b) if b != 0 => (false, b.abs(), v2.x),
        _ => return Err(refused(CellGridError::Parameter(format!("internal: square cells close round the wall by the steps ({a}, {b})")))),
    };
    let p = spec.size + spec.web;
    let pad = 2.0 * p + spec.size + spec.margin;
    let corners = [Vec2::new(-pad, wall.z_lo), Vec2::new(c + pad, wall.z_lo), Vec2::new(c + pad, wall.z_hi), Vec2::new(-pad, wall.z_hi)];
    let field = [Loop2 { segs: corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() }];
    let grid = crate::plan(&field, spec).map_err(refused)?;
    let index = |cell: &GridCell| if along_i { cell.i } else { cell.j };
    let mut kept = Vec::new();
    if let Some(first) = grid.cells.first() {
        // The column nearest x = C / 2, and the run of `period` columns centred on it.
        let mid = index(first) + ((c / 2.0 - first.center.x) / step).round() as i64;
        let base = mid - (period - 1) / 2;
        for cell in &grid.cells {
            // In the run when 0 <= index - base < period: a range test, no division.
            if !(0..period).contains(&(index(cell) - base)) {
                continue;
            }
            let not_a_box =
                || refused(CellGridError::Parameter(format!("internal: cell ({}, {}) is not a rectangle along the wall", cell.i, cell.j)));
            let [outline] = cell.loops.as_slice() else {
                return Err(not_a_box());
            };
            let mut lines = Vec::with_capacity(outline.segs.len());
            for seg in &outline.segs {
                let Seg2::Line { a, b } = *seg else {
                    return Err(not_a_box());
                };
                lines.push([[a.x, a.y], [b.x, b.y]]);
            }
            kept.push(WallCell {
                i: cell.i,
                j: cell.j,
                whole: cell.kind == CellKind::Whole,
                center: [cell.center.x, cell.center.y],
                lines,
                area: cell.area,
            });
        }
    }
    let mut out = if kept.is_empty() {
        // no cell: nothing to cut (the depth was checked above)
        WallCellPlan::default()
    } else {
        solidcraft_kernel::wall_sectors(wall, depth, spec.size, &kept).map_err(wall_refused)?
    };
    out.round = period as u32;
    out.warnings = grid.warnings.clone();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec2;

    fn square(side: f64) -> Loop2 {
        let p = |x, y| Vec2::new(x, y);
        Loop2::polygon(&[p(0.0, 0.0), p(side, 0.0), p(side, side), p(0.0, side)])
    }

    #[test]
    fn the_routed_grid_is_solidcores() {
        use crate::ops::cell_grid as ops;
        assert_eq!(CELL_GRID_LIMITS, CellGridLimits { min_size: ops::MIN_SIZE, max_sides: ops::MAX_SIDES, max_snap_inset: ops::MAX_SNAP_INSET });
        let spec = default_cell_grid();
        assert_eq!(spec, ops::default_spec());
        let field = [square(40.0)];
        let plan = plan_cell_grid(&field, &spec).unwrap();
        assert_eq!(plan, ops::plan_cell_grid(&field, &spec).unwrap());
        let cell = plan.cells.first().unwrap();
        assert_eq!(cell_regions(cell).unwrap(), ops::cell_regions(cell).unwrap());
        // a refusal carries solidcore's words whole
        let bad = CellGridSpec { size: f64::NAN, ..spec };
        let words = ops::plan_cell_grid(&field, &bad).unwrap_err().to_string();
        assert_eq!(plan_cell_grid(&field, &bad).unwrap_err(), solidcraft_kernel::KernelError::Invalid(words));
    }

    #[test]
    fn the_routed_sketched_grid_is_solidcores() {
        use crate::data::{Clip, SketchCell};
        use crate::ops::cell_grid as ops;
        // a sketched cell has no chords of its own to snap along, so it takes whole cells
        let spec = CellGridSpec { clip: Clip::Whole, ..default_cell_grid() };
        let field = [square(60.0)];
        let cell = SketchCell { profile: square(8.0), origin: None, pitch_x: 12.0, pitch_y: 12.0, stagger: 0.5, cell_angle: 0.0, flip: false };
        let plan = plan_sketch_cell_grid(&field, &cell, &spec).unwrap();
        assert!(!plan.cells.is_empty());
        assert_eq!(plan, ops::plan_sketch_cell_grid(&field, &cell, &spec).unwrap());
        // a refusal carries solidcore's words whole
        let bad = SketchCell { pitch_x: f64::NAN, ..cell };
        let words = ops::plan_sketch_cell_grid(&field, &bad, &spec).unwrap_err().to_string();
        assert_eq!(plan_sketch_cell_grid(&field, &bad, &spec).unwrap_err(), solidcraft_kernel::KernelError::Invalid(words));
    }
}

/// The cell grid on a cylinder wall: closure, the strip's cells kept once round, the
/// sectors' radii, sweeps and placements, and hostile walls.
#[cfg(test)]
mod wall_tests {
    use std::collections::BTreeSet;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, TAU};

    use super::*;
    use crate::Clip;
    use solidcraft_kernel::api::record::cell_grid_wall::WallSector;

    /// The direction a sector master's revolve turns in, as the kernel places the sectors
    /// (solidcore's `surface::wall_sectors::REVOLVE_SIGN`).
    const REVOLVE_SIGN: f64 = 1.0;

    /// The grid on the wall, as the route plans it.
    fn plan_wall(wall: &CylinderWall, spec: &CellGridSpec, depth: WallDepth) -> Result<WallCellPlan> {
        plan_wall_cell_grid(wall, spec, depth)
    }

    /// A point on the unrolled wall, as numbers.
    fn unroll_point(wall: &CylinderWall, p: [f64; 3]) -> Result<[f64; 2]> {
        unroll_wall_point(wall, Vec3::new(p[0], p[1], p[2])).map(|v| [v.x, v.y])
    }

    /// The anchor a grid on the wall gets when none is given.
    fn default_anchor(wall: &CylinderWall, spec: &CellGridSpec) -> Result<Vec2> {
        default_wall_anchor(wall, spec)
    }

    const SQRT3: f64 = 1.732_050_807_568_877_2;

    /// A tube of outside radius 30 and bore 27, 40 long along z, both ends flat caps: the
    /// outside wall.
    fn tube() -> CylinderWall {
        CylinderWall {
            axis_point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            x_dir: [1.0, 0.0, 0.0],
            tangent: [0.0, 1.0, 0.0],
            radius: 30.0,
            convex: true,
            z_lo: 0.0,
            z_hi: 40.0,
            facing_radius: Some(27.0),
            open_lo: true,
            open_hi: true,
            tol: 1e-6,
        }
    }

    /// The same tube's bore: x grows the other way round.
    fn bore() -> CylinderWall {
        CylinderWall { tangent: [0.0, -1.0, 0.0], radius: 27.0, convex: false, facing_radius: Some(30.0), ..tube() }
    }

    /// A solid rod of radius 30: no facing wall.
    fn rod() -> CylinderWall {
        CylinderWall { facing_radius: None, ..tube() }
    }

    /// Square cells of web 2 that close 18 round `wall`, whole clip, at the default anchor.
    fn closing_spec(wall: &CylinderWall) -> CellGridSpec {
        let c = TAU * wall.radius;
        let mut spec = CellGridSpec { shape: CellShape::Square, size: c / 18.0 - 2.0, web: 2.0, clip: Clip::Whole, ..CellGridSpec::default() };
        spec.anchor = default_anchor(wall, &spec).unwrap();
        spec
    }

    /// `v` turned right-handed by `angle` about the unit `k`.
    fn turn(k: [f64; 3], v: [f64; 3], angle: f64) -> [f64; 3] {
        let (s, c) = angle.det_sin_cos();
        let kv = k[0] * v[0] + k[1] * v[1] + k[2] * v[2];
        let kxv = [k[1] * v[2] - k[2] * v[1], k[2] * v[0] - k[0] * v[2], k[0] * v[1] - k[1] * v[0]];
        [0, 1, 2].map(|n| v[n] * c + kxv[n] * s + k[n] * kv * (1.0 - c))
    }

    fn apply(m: &[[f64; 4]; 4], p: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }

    /// The point of a sector's master at the fraction `f` of its sweep on the section's middle,
    /// placed and unrolled.
    fn unrolled_at(wall: &CylinderWall, plan: &WallCellPlan, s: &WallSector, f: f64) -> [f64; 2] {
        let m = &plan.masters[s.master as usize];
        let rm = (m.section_lo[0] + m.section_hi[0]) / 2.0;
        let zm = (m.section_lo[1] + m.section_hi[1]) / 2.0;
        let radial = turn(m.plane_y, m.plane_x, REVOLVE_SIGN * f * m.sweep);
        let p = [0, 1, 2].map(|n| m.plane_origin[n] + radial[n] * rm + m.plane_y[n] * zm);
        unroll_point(wall, apply(&s.placement, p)).unwrap()
    }

    /// Every sector's middle on the unrolled wall, sorted by row then round the wall.
    fn mids(wall: &CylinderWall, plan: &WallCellPlan) -> Vec<[f64; 2]> {
        let mut out: Vec<[f64; 2]> = plan.sectors.iter().map(|s| unrolled_at(wall, plan, s, 0.5)).collect();
        out.sort_by_key(|[x, z]| ((z * 1e6).round() as i64, (x * 1e6).round() as i64));
        out
    }

    /// The sectors of `plan` sit round `wall` as 18 cells of size `s` per row, a web apart:
    /// both ends of each sector half a cell from its middle, the middles one pitch apart, the
    /// gap web / r between neighbours, across the seam too.
    fn assert_evenly_round(wall: &CylinderWall, plan: &WallCellPlan, s: f64) {
        let r = wall.radius;
        let c = TAU * r;
        let p = c / 18.0;
        for sector in &plan.sectors {
            let [mid, _] = unrolled_at(wall, plan, sector, 0.5);
            let mut ends = [unrolled_at(wall, plan, sector, 0.0)[0], unrolled_at(wall, plan, sector, 1.0)[0]];
            ends.sort_by(f64::total_cmp);
            assert!((ends[0] - (mid - s / 2.0)).abs() < 1e-9, "{ends:?} round {mid}");
            assert!((ends[1] - (mid + s / 2.0)).abs() < 1e-9, "{ends:?} round {mid}");
        }
        let all = mids(wall, plan);
        for row in all.chunks(18) {
            for k in 0..18 {
                let next = if k == 17 { row[0][0] + c } else { row[k + 1][0] };
                let gap = (next - row[k][0]) / r - s / r;
                assert!((gap - (p - s) / r).abs() < 1e-9, "gap {gap} after {:?}", row[k]);
                assert!((row[k][1] - row[0][1]).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn square_cells_whose_pitch_divides_the_circumference_close_at_0_and_90_degrees() {
        let spec = CellGridSpec { shape: CellShape::Square, size: 5.0, web: 1.2, ..CellGridSpec::default() };
        assert_eq!(closing_steps(&spec, 18.0 * 6.2), Ok((18, 0)));
        let turned = CellGridSpec { angle: FRAC_PI_2, ..spec };
        assert_eq!(closing_steps(&turned, 18.0 * 6.2), Ok((0, -18)));
        // The anchor does not enter.
        let far = CellGridSpec { anchor: Vec2::new(1e8, -3e7), ..spec };
        assert_eq!(closing_steps(&far, 18.0 * 6.2), Ok((18, 0)));
    }

    #[test]
    fn a_size_that_does_not_go_round_is_refused_naming_the_two_nearest_that_do() {
        let spec = CellGridSpec { shape: CellShape::Square, size: 8.0, web: 2.0, clip: Clip::Whole, ..CellGridSpec::default() };
        let want = "square cells of size 8 and web 2 (pitch 10) do not go round evenly: the wall \
                is 188.50 mm round; size 8.472 closes with 18 cells, 7.921 with 19";
        assert_eq!(closing_steps(&spec, TAU * 30.0), Err(CellGridError::Layout(want.into())));
        assert_eq!(plan_wall(&tube(), &spec, WallDepth::Through), Err(refused(CellGridError::Layout(want.into()))));
    }

    #[test]
    fn hexagons_and_triangles_close_but_are_not_cut_into_a_wall_yet() {
        let (s, w) = (5.0, 1.2);
        let c = 12.0 * SQRT3 * (s + w);
        for (shape, steps) in [(CellShape::Hexagon, (24, -12)), (CellShape::Triangle, (12, 0))] {
            let spec = CellGridSpec { shape, size: s, web: w, clip: Clip::Whole, ..CellGridSpec::default() };
            assert_eq!(closing_steps(&spec, c), Ok(steps), "{shape:?}");
            let wall = CylinderWall { radius: c / TAU, facing_radius: Some(c / TAU - 3.0), ..tube() };
            match plan_wall(&wall, &spec, WallDepth::Through) {
                Err(KernelError::Invalid(m)) => assert!(m.starts_with("cell grid: on a cylinder wall only square cells"), "{m}"),
                other => panic!("{shape:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn whole_square_cells_round_a_tube_are_54_sectors_of_one_master() {
        let wall = tube();
        let spec = closing_spec(&wall);
        let plan = plan_wall(&wall, &spec, WallDepth::Through).unwrap();
        assert_eq!(plan.round, 18);
        assert_eq!(plan.sectors.len(), 54);
        assert_eq!(plan.masters.len(), 1);
        let m = &plan.masters[0];
        assert!((m.sweep - spec.size / 30.0).abs() < 1e-12);
        // Through the 3 mm wall, 0.6 past each surface.
        assert!((m.section_lo[0] - 26.4).abs() < 1e-12);
        assert!((m.section_hi[0] - 30.6).abs() < 1e-12);
        assert!((m.section_hi[1] - m.section_lo[1] - spec.size).abs() < 1e-12);
        assert!((plan.open_area - 54.0 * spec.size * spec.size).abs() < 1e-6);
        assert_evenly_round(&wall, &plan, spec.size);
        // Three rows round mid-height, one pitch apart.
        let p = TAU * 30.0 / 18.0;
        let rows: Vec<f64> = mids(&wall, &plan).chunks(18).map(|r| r[0][1]).collect();
        assert_eq!(rows.len(), 3);
        for (row, want) in rows.iter().zip([20.0 - p, 20.0, 20.0 + p]) {
            assert!((row - want).abs() < 1e-9, "{rows:?}");
        }
    }

    #[test]
    fn every_anchor_keeps_each_cell_of_the_wall_once() {
        let wall = tube();
        let c = TAU * 30.0;
        let p = c / 18.0;
        let want: BTreeSet<(i64, i64)> = (0..18).flat_map(|i| (-1..=1).map(move |j| (i, j))).collect();
        for x in [0.0, p / 2.0, c - 1e-12, -c] {
            let spec = CellGridSpec { anchor: Vec2::new(x, 20.0), ..closing_spec(&wall) };
            let plan = plan_wall(&wall, &spec, WallDepth::Through).unwrap();
            assert_eq!(plan.sectors.len(), 54, "anchor x {x}");
            let classes: BTreeSet<(i64, i64)> = plan.sectors.iter().map(|s| (s.i.rem_euclid(18), s.j)).collect();
            assert_eq!(classes, want, "anchor x {x}");
        }
    }

    #[test]
    fn square_cells_at_90_degrees_are_the_cells_at_0_and_30_degrees_is_refused() {
        let wall = tube();
        let spec = closing_spec(&wall);
        let flat = plan_wall(&wall, &spec, WallDepth::Through).unwrap();
        let turned_spec = CellGridSpec { angle: FRAC_PI_2, ..spec };
        let turned = plan_wall(&wall, &turned_spec, WallDepth::Through).unwrap();
        assert_eq!(turned.round, 18);
        assert_eq!(turned.masters, flat.masters);
        let (a, b) = (mids(&wall, &flat), mids(&wall, &turned));
        assert_eq!(a.len(), b.len());
        for (p, q) in a.iter().zip(&b) {
            assert!((p[0] - q[0]).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9, "{p:?} {q:?}");
        }
        let slanted = CellGridSpec { angle: FRAC_PI_6, ..spec };
        assert_eq!(
            plan_wall(&wall, &slanted, WallDepth::Through),
            Err(refused(CellGridError::Parameter("on a cylinder wall only square cells at 0° or 90° are supported yet".into())))
        );
    }

    #[test]
    fn a_free_clipped_cell_at_an_open_end_reaches_past_it_and_at_a_closed_end_is_refused() {
        let wall = tube();
        let spec = CellGridSpec { clip: Clip::Free, ..closing_spec(&wall) };
        let plan = plan_wall(&wall, &spec, WallDepth::Through).unwrap();
        // Rows at 20 + k p for k in -2..=2; the outer two are trimmed to the ends.
        assert_eq!(plan.sectors.len(), 90);
        let ov = 0.6;
        let bottom = |s: &WallSector| s.placement[2][3];
        let top = |s: &WallSector| s.placement[2][3] + plan.masters[s.master as usize].section_hi[1];
        let lowest = plan.sectors.iter().map(bottom).fold(f64::INFINITY, f64::min);
        let highest = plan.sectors.iter().map(top).fold(f64::NEG_INFINITY, f64::max);
        assert!((lowest - (0.0 - ov)).abs() < 1e-9, "{lowest}");
        assert!((highest - (40.0 + ov)).abs() < 1e-9, "{highest}");
        assert_eq!(plan.sectors.iter().filter(|&s| (top(s) - 40.6).abs() < 1e-9).count(), 18);
        let closed = CylinderWall { open_hi: false, ..wall };
        match plan_wall(&closed, &spec, WallDepth::Through) {
            Err(KernelError::Invalid(m)) => assert!(m.starts_with("cell grid: cells reach the wall's end"), "{m}"),
            other => panic!("{other:?}"),
        }
        // Whole cells stay clear of the closed end.
        assert!(plan_wall(&closed, &closing_spec(&wall), WallDepth::Through).is_ok());
    }

    #[test]
    fn a_depth_the_wall_cannot_take_is_refused() {
        let spec = closing_spec(&tube());
        assert_eq!(
            plan_wall(&tube(), &spec, WallDepth::Blind(4.0)),
            Err(refused(CellGridError::Parameter("depth 4 is more than the wall's 3 mm; leave depth out to cut through".into())))
        );
        // The wall's thickness is through.
        assert_eq!(plan_wall(&tube(), &spec, WallDepth::Blind(3.0)), plan_wall(&tube(), &spec, WallDepth::Through));
        let blind = plan_wall(&tube(), &spec, WallDepth::Blind(1.5)).unwrap();
        assert!((blind.masters[0].section_lo[0] - 28.5).abs() < 1e-12);
        assert!((blind.masters[0].section_hi[0] - 30.6).abs() < 1e-12);
        // A rod: no bore to cut through to, and no depth to its axis.
        match plan_wall(&rod(), &spec, WallDepth::Through) {
            Err(KernelError::Invalid(m)) => assert!(m.starts_with("cell grid: the body has no bore"), "{m}"),
            other => panic!("{other:?}"),
        }
        for d in [30.0, 31.0, 0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(plan_wall(&rod(), &spec, WallDepth::Blind(d)).is_err(), "depth {d}");
        }
        let groove = plan_wall(&rod(), &spec, WallDepth::Blind(2.0)).unwrap();
        assert!((groove.masters[0].section_lo[0] - 28.0).abs() < 1e-12);
    }

    #[test]
    fn a_bore_unrolls_the_other_way_round_and_its_sectors_follow() {
        let (outside, inside) = (tube(), bore());
        let a = 0.1_f64;
        let [x, z] = unroll_point(&outside, [30.0 * a.det_cos(), 30.0 * a.det_sin(), 5.0]).unwrap();
        assert!((x - 3.0).abs() < 1e-12 && (z - 5.0).abs() < 1e-12);
        let [x, _] = unroll_point(&inside, [27.0 * a.det_cos(), 27.0 * a.det_sin(), 5.0]).unwrap();
        assert!((x - (TAU * 27.0 - 2.7)).abs() < 1e-9, "{x}");
        let spec = closing_spec(&inside);
        let plan = plan_wall(&inside, &spec, WallDepth::Through).unwrap();
        assert_eq!(plan.sectors.len(), 54);
        let m = &plan.masters[0];
        assert!((m.section_lo[0] - 26.4).abs() < 1e-12);
        assert!((m.section_hi[0] - 30.6).abs() < 1e-12);
        assert_evenly_round(&inside, &plan, spec.size);
        let blind = plan_wall(&inside, &spec, WallDepth::Blind(1.0)).unwrap();
        assert!((blind.masters[0].section_hi[0] - 28.0).abs() < 1e-12);
    }

    #[test]
    fn a_hostile_wall_or_grid_is_an_error_not_a_panic() {
        let spec = closing_spec(&tube());
        let walls = [
            CylinderWall { radius: f64::NAN, ..tube() },
            CylinderWall { radius: f64::INFINITY, ..tube() },
            CylinderWall { axis: [f64::NAN, 0.0, 1.0], ..tube() },
            CylinderWall { axis_point: [0.0, f64::INFINITY, 0.0], ..tube() },
            CylinderWall { z_hi: f64::INFINITY, ..tube() },
            CylinderWall { z_hi: -1.0, ..tube() },
            CylinderWall { tol: f64::NAN, ..tube() },
            CylinderWall { facing_radius: Some(f64::NAN), ..tube() },
            CylinderWall { tangent: [1.0, 0.0, 0.0], ..tube() },
            CylinderWall { axis: [0.0, 0.0, 2.0], ..tube() },
            CylinderWall { radius: 1e-9, facing_radius: None, ..tube() },
            CylinderWall { radius: 1e9, facing_radius: Some(1e9 - 3.0), ..tube() },
        ];
        for wall in &walls {
            assert!(plan_wall(wall, &spec, WallDepth::Through).is_err(), "{wall:?}");
            assert!(plan_wall(wall, &spec, WallDepth::Blind(1e-10)).is_err(), "{wall:?}");
        }
        for wall in &walls[..10] {
            assert!(unroll_point(wall, [1.0, 2.0, 3.0]).is_err(), "{wall:?}");
            assert!(default_anchor(wall, &spec).is_err(), "{wall:?}");
        }
        assert!(unroll_point(&tube(), [f64::NAN, 0.0, 0.0]).is_err());
        assert!(unroll_point(&tube(), [0.0, 0.0, 7.0]).is_err());
        for bad in [f64::NAN, f64::INFINITY, -1.0, 0.0, 1e300] {
            assert!(closing_steps(&spec, bad).is_err(), "{bad}");
        }
        let grids = [
            CellGridSpec { size: f64::NAN, ..spec },
            CellGridSpec { web: f64::INFINITY, ..spec },
            CellGridSpec { angle: f64::NAN, ..spec },
            CellGridSpec { anchor: Vec2::new(f64::INFINITY, 0.0), ..spec },
        ];
        for grid in &grids {
            assert!(plan_wall(&tube(), grid, WallDepth::Through).is_err(), "{grid:?}");
        }
        // A billion cells round: closes, then the strip reaches too many cells.
        let tiny = CellGridSpec { size: 1e-3, web: 1e-3, anchor: Vec2::new(1e-3, 20.0), ..spec };
        let r = 1e9 * 2e-3 / TAU;
        let huge = CylinderWall { radius: r, facing_radius: Some(r - 3.0), ..tube() };
        match plan_wall(&huge, &tiny, WallDepth::Through) {
            Err(KernelError::Invalid(m)) => {
                assert!(m.starts_with("cell grid: the field reaches ") && m.contains(" lattice cells, more than the "), "{m}")
            }
            other => panic!("{other:?}"),
        }
    }

    /// A tube of outside radius 20 and bore 17, 40 long.
    fn tube20() -> CylinderWall {
        CylinderWall { radius: 20.0, facing_radius: Some(17.0), ..tube() }
    }

    /// Square cells of pitch 2 pi 20 / 20 round the radius-20 wall (size 5.2832, web 1), whole
    /// clip: the default spec is hexagons with snap, which a wall refuses.
    fn spec20() -> CellGridSpec {
        let pitch = TAU * 20.0 / 20.0;
        CellGridSpec { shape: CellShape::Square, clip: Clip::Whole, size: pitch - 1.0, web: 1.0, ..CellGridSpec::default() }
    }

    #[test]
    fn a_tube_wall_is_planned_in_record_types() {
        let plan = plan_wall_cell_grid(&tube20(), &spec20(), WallDepth::Through).unwrap();
        assert_eq!(plan.round, 20);
        assert!(!plan.sectors.is_empty() && !plan.masters.is_empty());
        assert!(plan.sectors.iter().all(|s| (s.master as usize) < plan.masters.len()));
    }

    /// A wall 2 mm high keeps no whole cell of side 5.2832, and a depth it cannot take is still
    /// refused, as the old `plan_wall` did by taking the sectors' radii before it planned the
    /// strip: the wall is 20 - 17 = 3 mm, so a depth of 5 is "more than the wall's 3 mm", and a
    /// cut through or to 2 mm gives a plan with no sector that still goes round by 20.
    #[test]
    fn a_wall_that_keeps_no_cell_still_refuses_a_depth_it_cannot_take() {
        let low = CylinderWall { z_lo: 0.0, z_hi: 2.0, ..tube20() };
        for depth in [WallDepth::Through, WallDepth::Blind(2.0)] {
            let plan = plan_wall_cell_grid(&low, &spec20(), depth).unwrap();
            assert!(plan.sectors.is_empty() && plan.masters.is_empty());
            assert_eq!(plan.round, 20);
        }
        assert_eq!(
            plan_wall_cell_grid(&low, &spec20(), WallDepth::Blind(5.0)),
            Err(refused(CellGridError::Parameter("depth 5 is more than the wall's 3 mm; leave depth out to cut through".into())))
        );
        assert_eq!(
            plan_wall_cell_grid(&low, &spec20(), WallDepth::Blind(0.0)),
            Err(refused(CellGridError::Parameter("the depth must be a positive length, not 0".into())))
        );
        // The anchor asks about the wall alone: a rod, which no cut goes through, still has one.
        let rod = CylinderWall { facing_radius: None, ..low };
        assert!(default_wall_anchor(&rod, &spec20()).is_ok());
        assert_eq!(
            plan_wall_cell_grid(&rod, &spec20(), WallDepth::Through),
            Err(refused(CellGridError::Parameter("the body has no bore under this wall; give a `depth`".into())))
        );
    }

    #[test]
    fn a_refused_parameter_is_an_error_not_a_panic() {
        let spec = CellGridSpec { size: f64::NAN, ..spec20() };
        assert!(plan_wall_cell_grid(&tube20(), &spec, WallDepth::Through).is_err());
    }

    #[test]
    fn a_point_on_the_wall_unrolls_to_arc_length_and_height() {
        // A quarter turn round (0, 20, 5) from the x axis: 20 * pi / 2 along the wall.
        let at = unroll_wall_point(&tube20(), Vec3::new(0.0, 20.0, 5.0)).unwrap();
        assert!((at.x - 10.0 * std::f64::consts::PI).abs() < 1e-9);
        assert!((at.y - 5.0).abs() < 1e-9);
    }

    #[test]
    fn the_default_anchor_is_half_a_pitch_round_at_mid_height() {
        let spec = spec20();
        let pitch = spec.size + spec.web;
        let at = default_wall_anchor(&tube20(), &spec).unwrap();
        assert!((at.x - pitch / 2.0).abs() < 1e-9);
        assert!((at.y - 20.0).abs() < 1e-9);
    }
}
