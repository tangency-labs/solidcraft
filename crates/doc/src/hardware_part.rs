//! Exact purchased press-in parts, independent of mounting holes, sheets and feature records.
//! The local origin is the picked face, and +Z is the outward hole axis. Geometry calculations
//! belong to cad-geom; this module chooses catalogue dimensions and sequences kernel calls.

use cad_geom::cylinder::{InsertCylinder, InsertDimensions, insert_cylinders, insert_faces};
use solidcraft_kernel::{self as kernel, BoolOp};

use crate::hardware_catalog::{HardwareKind, hardware_outer};
use crate::thread_forms::ScrewThread;

/// Cosmetic thread data in the part's local frame; it changes neither topology nor volume.
#[derive(Clone, Debug)]
pub struct PartThread {
    pub size: ScrewThread,
    pub cylinder: InsertCylinder,
    pub internal: bool,
}

/// A standalone exact part and its cosmetic thread, ready to place at a mounting hole.
#[derive(Clone, Debug)]
pub struct HardwarePart {
    pub body: kernel::Body,
    pub thread: PartThread,
    pub shank_radius: f64,
}

/// Build a part about the local Z axis from its kind, metric thread, overall length and stock
/// thickness. Nuts need no overall length. Studs omit their embedded head and blind standoffs
/// their embedded hex: the body includes only what fills the hole and stands outside it.
pub fn hardware_part(kind: HardwareKind, thread: &str, overall_length: Option<f64>, thickness: f64) -> crate::Result<HardwarePart> {
    let outer = hardware_outer(kind, thread, thickness, overall_length).ok_or_else(|| {
        let why = if kind.has_length() && overall_length.is_some_and(|length| length <= thickness) {
            "the length is not greater than the sheet thickness"
        } else if kind == HardwareKind::Standoff && overall_length.is_some_and(|length| length < 6.0) {
            "a blind standoff must be at least 6 mm long"
        } else {
            "the table has no outer sizes or permitted shank code for this thread and sheet thickness"
        };
        crate::DocError::Invalid(format!("{} {}: {why}; no hardware part", thread, kind.label()))
    })?;
    let size = crate::read_thread(thread).map_err(|error| crate::DocError::Invalid(error.to_string()))?;
    let bore = (kind != HardwareKind::Stud).then_some((size.major_diameter, outer.bore_depth));
    let faces = insert_faces(thickness).ok_or_else(|| crate::DocError::Invalid("invalid hardware part thickness".into()))?;
    let (pieces, bore, threaded) = insert_cylinders(
        faces,
        true,
        InsertDimensions {
            thickness,
            shank_diameter: outer.shank_diameter,
            head: [outer.head_diameter, outer.head_height],
            depth: outer.depth,
            bore,
            projects: kind.has_length(),
        },
    )
    .ok_or_else(|| crate::DocError::Invalid("invalid hardware part dimensions".into()))?;
    let cylinder = |c: InsertCylinder| kernel::cylinder(c.base, c.axis, c.radius, c.length);
    let mut pieces = pieces.into_iter();
    let first = pieces.next().ok_or_else(|| crate::DocError::Invalid("hardware part has no shank".into()))?;
    let shank_radius = first.radius;
    let mut body = cylinder(first)?;
    for piece in pieces {
        body = kernel::boolean(&body, &cylinder(piece)?, BoolOp::Union)?
            .ok_or_else(|| crate::DocError::Invalid("hardware union left no body".into()))?;
    }
    if let Some(bore) = bore {
        body = kernel::boolean(&body, &cylinder(bore)?, BoolOp::Cut)?.ok_or_else(|| crate::DocError::Invalid("hardware bore left no body".into()))?;
    }
    Ok(HardwarePart { body, thread: PartThread { size, cylinder: threaded, internal: kind != HardwareKind::Stud }, shank_radius })
}
