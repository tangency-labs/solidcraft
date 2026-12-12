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

/// One flat face of a plate parallel to the sketch plane (design 6.1).
#[derive(Clone, Debug, PartialEq)]
pub struct PlateFace {
    /// The face's regions in the plane's coordinates.
    pub regions: Vec<Region2>,
    /// Its level along the plane's normal (0 in the plane).
    pub level: f64,
    /// Whether its outward normal is the plane's normal.
    pub up: bool,
    /// Whether its level is within [`PlateOutline::tolerance`] of 0: the face lies in the plane.
    pub in_plane: bool,
}

/// A plate's outline seen along a plane's normal (design 6.1): the union of its flat faces facing
/// along the normal, with every flat face parallel to the plane and the faces not read.
#[derive(Clone, Debug, PartialEq)]
pub struct PlateOutline {
    /// The union of the regions of the faces facing along the normal: empty when there is none.
    pub regions: Vec<Region2>,
    /// The flat faces parallel to the plane, in the body's face order.
    pub faces: Vec<PlateFace>,
    /// Faces along the normal (walls).
    pub walls: usize,
    /// Faces neither parallel nor along the normal (a chamfer, a rounded edge): not read.
    pub other: usize,
    /// The tolerance the faces were read and united to (mm).
    pub tolerance: f64,
}

/// The outline of the plate `body` seen along `plane`'s normal (design 6.1): its flat faces
/// parallel to the plane read exactly ([`solidcraft_kernel::parallel_faces`]), and the union of
/// those facing along the normal ([`solidcraft_kernel::planar_regions_boolean`], no boolean for
/// one face). A face is `in_plane` when its level is within the read tolerance of 0.
///
/// # Errors
/// The kernel's, for a mesh body, a body without size, a face not read exactly and a union that
/// is refused.
pub fn living_hinge_plate_outline(body: &solidcraft_kernel::Body, plane: &cad_values::Plane) -> Result<PlateOutline> {
    let read = solidcraft_kernel::parallel_faces(body, plane)?;
    let tolerance = read.tolerance;
    let faces: Vec<PlateFace> =
        read.faces.into_iter().map(|f| PlateFace { in_plane: f.level.abs() <= tolerance, regions: f.regions, level: f.level, up: f.up }).collect();
    let mut regions: Option<Vec<Region2>> = None;
    for f in faces.iter().filter(|f| f.up) {
        regions = Some(match regions {
            None => f.regions.clone(),
            Some(acc) => solidcraft_kernel::planar_regions_boolean(&acc, &f.regions, solidcraft_kernel::BoolOp::Union, tolerance)?,
        });
    }
    Ok(PlateOutline { regions: regions.unwrap_or_default(), faces, walls: read.walls, other: read.other, tolerance })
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

    /// Twice the signed area of a loop of lines (shoelace), for the plate tests.
    fn line_area2(l: &Loop2) -> f64 {
        l.segs
            .iter()
            .map(|s| match s {
                cad_values::Seg2::Line { a, b } => a.x * b.y - b.x * a.y,
                _ => panic!("a plate loop of lines only"),
            })
            .sum()
    }

    /// The plate of the plate tests: 40 x 20, 2 thick, its top in the XY plane.
    fn plate() -> solidcraft_kernel::Body {
        solidcraft_kernel::box_solid(cad_values::Vec3::new(0.0, 0.0, -2.0), cad_values::Vec3::new(40.0, 20.0, 0.0)).unwrap()
    }

    #[test]
    fn plate_outline_of_a_plain_plate_is_its_top() {
        let o = living_hinge_plate_outline(&plate(), &cad_values::Plane::XY).unwrap();
        assert_eq!(o.faces.len(), 2);
        assert_eq!((o.walls, o.other), (4, 0));
        let top: Vec<_> = o.faces.iter().filter(|f| f.up).collect();
        assert_eq!(top.len(), 1);
        assert!(top[0].in_plane);
        assert!(o.faces.iter().any(|f| !f.up && !f.in_plane));
        assert_eq!(o.regions.len(), 1);
        assert!(o.regions[0].holes.is_empty());
        assert!((line_area2(&o.regions[0].outer) - 1600.0).abs() < 1e-6);
    }

    #[test]
    fn plate_outline_of_a_recessed_plate_fills_the_recess() {
        // the pocket x in [10, 30], y in [5, 15], from 1 below the top to 1 above it
        let pocket = solidcraft_kernel::box_solid(cad_values::Vec3::new(10.0, 5.0, -1.0), cad_values::Vec3::new(30.0, 15.0, 1.0)).unwrap();
        let body = solidcraft_kernel::boolean(&plate(), &pocket, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let o = living_hinge_plate_outline(&body, &cad_values::Plane::XY).unwrap();
        let up: Vec<_> = o.faces.iter().filter(|f| f.up).collect();
        assert_eq!(up.len(), 2, "the top and the recess floor");
        assert_eq!(up.iter().filter(|f| f.in_plane).count(), 1);
        assert_eq!(o.walls, 8);
        assert_eq!(o.other, 0);
        // the floor fills the top face's hole through their coincident edges
        assert_eq!(o.regions.len(), 1);
        assert!(o.regions[0].holes.is_empty());
        assert!((line_area2(&o.regions[0].outer) - 1600.0).abs() < 1e-6);
    }

    #[test]
    fn plate_outline_of_a_body_seen_edge_on_has_no_up_face() {
        let o = living_hinge_plate_outline(&plate(), &cad_values::Plane::XZ).unwrap();
        assert_eq!(o.faces.iter().filter(|f| f.up).count(), 1);
        assert_eq!(o.regions.len(), 1);
    }
}
