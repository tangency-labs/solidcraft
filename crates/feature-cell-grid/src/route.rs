//! The cell grid as the rest of SolidCraft calls it: the crate's planner, a refusal as
//! [`solidcraft_kernel::KernelError::Invalid`] with the planner's words.

use crate::api::CellGridLimits;
use crate::data::{CellGridPlan, CellGridSpec, GridCell, SketchCell};
use crate::living_hinge as hinge;
use crate::living_hinge::data::{HingeSlot, LivingHingePlan, LivingHingeSpec};
use crate::living_hinge::{LivingHingeError, NearEdge};
use crate::{CellGridError, MAX_SIDES, MAX_SNAP_INSET, MIN_SIZE};
use cad_values::{Loop2, Region2, Vec2};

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

/// The living hinge planner's refusal, its words whole.
fn hinge_refused(e: LivingHingeError) -> KernelError {
    KernelError::Invalid(e.to_string())
}

/// The pattern a new living hinge starts from.
pub fn default_living_hinge() -> LivingHingeSpec {
    hinge::convert::record_spec(&hinge::LivingHingeSpec::default())
}

/// The loops of the area (`field: true`) or the plate in the hinge frame of `angle`, refused as
/// that input when a curve cannot be followed by chords.
fn frame_loops(loops: &[Loop2], angle: f64, field: bool) -> std::result::Result<Vec<Vec<NearEdge>>, LivingHingeError> {
    loops
        .iter()
        .map(|lp| {
            hinge::frame_loop(lp, angle).ok_or_else(|| {
                let why = "a curve of it cannot be followed by chords".to_owned();
                if field { LivingHingeError::Field(why) } else { LivingHingeError::Plate(why) }
            })
        })
        .collect()
}

/// The slots of a living hinge over the area `field` in the plate's outline `plate`, both closed
/// loops of the sketch plane, with the slots along `angle` (radians, from the sketch's X axis).
/// The lattice is centred on the area, or anchored at the sketch point `anchor`. The plan is in
/// the hinge frame (`u` along the slots, `v` across the rows). A refusal is
/// [`solidcraft_kernel::KernelError::Invalid`] with the planner's words.
pub fn plan_living_hinge(field: &[Loop2], plate: &[Loop2], spec: &LivingHingeSpec, angle: f64, anchor: Option<Vec2>) -> Result<LivingHingePlan> {
    let f = frame_loops(field, angle, true).map_err(hinge_refused)?;
    let p = frame_loops(plate, angle, false).map_err(hinge_refused)?;
    let anchor = anchor.map(|a| hinge::frame_point((a.x, a.y), angle));
    let plan = hinge::plan(&f, &p, None, &hinge::convert::spec(spec), anchor).map_err(hinge_refused)?;
    Ok(hinge::convert::record_plan(&plan, spec.slot_width))
}

/// Whether the area `field` and the plate's outline `plate` overlap: touching along an edge or at
/// a point is not meeting. `false` when either cannot be followed by chords.
pub fn living_hinge_meets(field: &[Loop2], plate: &[Loop2]) -> bool {
    match (frame_loops(field, 0.0, true), frame_loops(plate, 0.0, false)) {
        (Ok(f), Ok(p)) => hinge::meets(&f, &p),
        _ => false,
    }
}

/// The region of `slot` in the hinge frame: a stadium `slot_width` wide around its centre line.
pub fn living_hinge_slot_region(slot: &HingeSlot, slot_width: f64) -> Region2 {
    hinge::slot_region(&hinge::convert::slot(slot), slot_width)
}

#[cfg(test)]
mod tests {
    use super::*;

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
