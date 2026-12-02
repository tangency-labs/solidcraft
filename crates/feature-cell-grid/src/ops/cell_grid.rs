//! Planning a cell grid over a profile, under the names the cell grid interface gave it: the
//! crate's own planner ([`crate::plan`], [`crate::plan_sketch`]) on the crate's own data
//! ([`crate::data`]).

use crate::data::{CellGridPlan, CellGridSpec, GridCell, SketchCell};
use cad_values::{Loop2, Region2, Vec2};

pub use crate::{CellGridError, FLATTEN_TOL, MAX_CELL_REACH, MAX_CELL_SEGMENTS, MAX_CELLS, MAX_COORD, MAX_SIDES, MAX_SNAP_INSET, MIN_SIZE};

/// The grid a new cell grid starts from.
#[must_use]
pub fn default_spec() -> CellGridSpec {
    CellGridSpec::default()
}

/// The cells of the grid `spec` over `field` ([`crate::plan`]).
///
/// # Errors
///
/// [`CellGridError`]: a parameter or the field is refused, or the field reaches more than
/// [`MAX_CELLS`] lattice cells.
pub fn plan_cell_grid(field: &[Loop2], spec: &CellGridSpec) -> Result<CellGridPlan, CellGridError> {
    crate::plan(field, spec)
}

/// The cells of the sketched cell `cell` on its lattice over `field` ([`crate::plan_sketch`]).
///
/// # Errors
///
/// [`CellGridError`]: a parameter, the profile or the field is refused, a cell overlaps a neighbour
/// or comes nearer than the web, or the field reaches more than [`MAX_CELLS`] lattice cells.
pub fn plan_sketch_cell_grid(field: &[Loop2], cell: &SketchCell, spec: &CellGridSpec) -> Result<CellGridPlan, CellGridError> {
    crate::plan_sketch(field, cell, spec)
}

/// The origin, in the sketch plane, of lattice cell `(i, j)` of the sketched cell `cell`.
///
/// # Errors
///
/// [`CellGridError`] when a parameter is refused.
pub fn sketch_cell_center(spec: &CellGridSpec, cell: &SketchCell, i: i64, j: i64) -> Result<Vec2, CellGridError> {
    crate::sketch_cell_center(spec, cell, i, j)
}

/// The opening of `cell` as regions ([`GridCell::regions`]).
///
/// # Errors
///
/// [`CellGridError`] when a loop has no decided orientation or a hole lies in no outer loop.
pub fn cell_regions(cell: &GridCell) -> Result<Vec<Region2>, CellGridError> {
    cell.regions()
}

/// The centre, in the sketch plane, of lattice cell `(i, j)` of the grid `spec`.
///
/// # Errors
///
/// [`CellGridError`] when a parameter is refused.
pub fn cell_center(spec: &CellGridSpec, i: i64, j: i64) -> Result<Vec2, CellGridError> {
    crate::cell_center(spec, i, j)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(side: f64) -> Loop2 {
        let p = |x, y| Vec2::new(x, y);
        Loop2::polygon(&[p(0.0, 0.0), p(side, 0.0), p(side, side), p(0.0, side)])
    }

    #[test]
    fn a_square_field_is_planned_in_record_types() {
        let spec = CellGridSpec { size: 5.0, web: 1.0, ..default_spec() };
        let plan = plan_cell_grid(&[square(40.0)], &spec).unwrap();
        assert!(!plan.cells.is_empty());
        assert_eq!(plan.cells.len(), plan.whole + plan.partial);
        assert!(plan.cells.iter().all(|c| !c.loops.is_empty() && c.area > 0.0));
        let area: f64 = plan.cells.iter().map(|c| c.area).sum();
        assert!((area - plan.open_area).abs() < 1e-6);
    }

    #[test]
    fn a_refused_parameter_is_an_error_not_a_panic() {
        let spec = CellGridSpec { size: f64::NAN, ..default_spec() };
        assert!(matches!(plan_cell_grid(&[square(10.0)], &spec), Err(CellGridError::Parameter(_))));
        assert!(cell_center(&spec, 0, 0).is_err());
    }

    #[test]
    fn a_sketched_cell_is_planned_in_record_types_and_snap_is_refused() {
        let cell = SketchCell { profile: square(10.0), origin: None, pitch_x: 12.0, pitch_y: 12.0, stagger: 0.0, cell_angle: 0.0, flip: false };
        let spec = CellGridSpec { clip: crate::data::Clip::Whole, web: 2.0, anchor: Vec2::new(5.0, 5.0), ..default_spec() };
        // Cell i covers [12 i, 12 i + 10]: i = 0..=2 fit in [0, 40] (the last ends at 34).
        let plan = plan_sketch_cell_grid(&[square(40.0)], &cell, &spec).unwrap();
        assert_eq!((plan.whole, plan.partial), (9, 0));
        let snap = CellGridSpec { clip: crate::data::Clip::Snap, ..spec };
        assert!(matches!(plan_sketch_cell_grid(&[square(40.0)], &cell, &snap), Err(CellGridError::Parameter(_))));
        let c = sketch_cell_center(&spec, &cell, 2, 1).unwrap();
        assert_eq!((c.x, c.y), (29.0, 17.0));
    }

    #[test]
    fn the_centre_of_the_anchor_cell_is_the_anchor() {
        let spec = CellGridSpec { anchor: Vec2::new(3.0, 4.0), ..default_spec() };
        let c = cell_center(&spec, 0, 0).unwrap();
        assert_eq!((c.x, c.y), (3.0, 4.0));
    }
}
