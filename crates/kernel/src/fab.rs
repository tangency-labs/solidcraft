//! Slice for Laser / CNC: a body cut into flat parts for sheet stock and those parts packed onto
//! sheets, through solidcore's recipe ([`solidcore_ops::fab`]). Nothing here computes geometry;
//! every call into solidcore runs under [`crate::guard`].

use solidcore_ops::fab::Sheet;
pub use solidcore_ops::fab::{
    Axis, DEFAULT_KERF, DEFAULT_SETTINGS, DEFAULT_SHEETS, DEFAULT_TOOL_DIAMETER, FabResult, FabSettings, FlatError, Frame, MAX_DOWELS, MAX_SLICES,
    Machine, PartKind, Shape, SheetSettings, Style, Warning,
};

pub use solidcore_record::{Vec2, Vec3};
pub use solidcore_tess::PlateFrame;

use crate::{Body, KernelError, Result};

/// `body` cut into flat parts as `settings` say: the outer error when the kernel fails, the inner
/// one when the slicing refuses (callers report the [`FlatError`] itself). `body` is unchanged.
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body; [`KernelError::Failed`] for a body the kernel cannot
/// take as it stands (its record converted once, as every face query converts it) or a slicing
/// it fails; [`KernelError::Internal`] for a panic in the kernel.
pub fn slice_body(body: &Body, settings: &FabSettings) -> Result<std::result::Result<FabResult, FlatError>> {
    body.require_brep("Slice for Laser / CNC")?;
    crate::guard("slice for laser / CNC", || {
        let form = body.ops_body().ok_or_else(|| KernelError::Failed("slicing: the kernel cannot take this body".into()))?;
        let (ops_body, _) = &*form;
        solidcore_ops::fab::slice_body(ops_body, settings).map_err(|e| KernelError::Failed(format!("slicing the body: {e}")))
    })
}

/// The parts of `result` finished for the machine of `sheets` and packed onto sheets: the outer
/// error when the kernel fails, the inner one when the packing refuses (a part that fits on no
/// sheet).
pub fn layout_sheets(result: &FabResult, sheets: &SheetSettings) -> Result<std::result::Result<Vec<Sheet>, FlatError>> {
    crate::guard("packing parts onto sheets", || Ok(solidcore_ops::fab::layout_sheets(result, sheets)))
}

/// The area of a part's material (mm²).
pub fn part_area(shape: &Shape) -> Result<f64> {
    crate::guard("the area of a flat part", || Ok(solidcore_ops::fab::part_area(shape)))
}

/// The width and height `[w, h]` of a part's outline in its own frame (mm), `None` without
/// points.
pub fn part_size(shape: &Shape) -> Result<Option<[f64; 2]>> {
    crate::guard("the size of a flat part", || Ok(solidcore_ops::fab::part_size(shape)))
}

/// The mesh of a flat part `thickness` thick, its `rings` (outer first, then holes, in the part's
/// own 2D coordinates) placed by `frame`: what the Slice preview draws for each part.
#[must_use]
pub fn plate(rings: &[Vec<[f64; 2]>], frame: &PlateFrame, thickness: f64) -> solidcore_tess::Mesh {
    solidcore_tess::plate(rings, frame, thickness)
}

/// The triangles that fill `rings` (outer first, then holes): what the Sheets view shades.
#[must_use]
pub fn fill(rings: &[Vec<[f64; 2]>]) -> Vec<[solidcore_record::Vec2; 3]> {
    solidcore_tess::fill(rings)
}

/// The corners of a [`plate`]'s triangles in drawing order, three a triangle, each with its
/// normal: what the Slice preview shades.
#[must_use]
pub fn plate_corners(mesh: &solidcore_tess::Mesh) -> Vec<(solidcore_record::Vec3, solidcore_record::Vec3)> {
    solidcore_tess::shaded_corners(mesh)
}

/// How many triangles a [`plate`] has: what the Slice preview counts against its budget.
#[must_use]
pub fn plate_triangles(mesh: &solidcore_tess::Mesh) -> usize {
    mesh.triangle_count()
}
