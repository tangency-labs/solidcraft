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
/// Most steps of a lattice round the wall (the cells round it fit a `u32`, with room).
const MAX_STEPS: f64 = 2_147_483_647.0;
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
/// The anchor does not enter.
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
    let det = v1.x * v2.y - v1.y * v2.x;
    if !(det.is_finite() && det != 0.0) {
        return Err(CellGridError::Parameter("the lattice's steps are parallel".into()));
    }
    let a = c * v2.y / det;
    let b = -c * v1.y / det;
    if a.is_finite() && b.is_finite() && a.abs() <= MAX_STEPS && b.abs() <= MAX_STEPS {
        let (ar, br) = (a.round(), b.round());
        let rx = ar * v1.x + br * v2.x - c;
        let ry = ar * v1.y + br * v2.y;
        if (ar != 0.0 || br != 0.0) && rx.det_hypot(ry) <= 1e-9 * c {
            return Ok((ar as i64, br as i64));
        }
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
            let not_a_box = || refused(CellGridError::Parameter(format!("internal: cell ({}, {}) is not a rectangle along the wall", cell.i, cell.j)));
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
            kept.push(WallCell { i: cell.i, j: cell.j, whole: cell.kind == CellKind::Whole, center: [cell.center.x, cell.center.y], lines, area: cell.area });
        }
    }
    let mut out = if kept.is_empty() {
        // no cell: the depth is still the kernel's to refuse, which it does only with cells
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
