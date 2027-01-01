//! The thickness of a part that is one flat plate, for the lists that name a weld's parts (`weld.export`).

use solidcraft_kernel::{Body, levels_along_direction};

use super::{TOUCH, plate_thickness, two_largest};

/// How thick `body` is (mm), where it is one flat plate: straight through from its largest face, with no
/// more of the part past either side. `None` for any other part (a section, a tube, a bent sheet, a mesh),
/// whose wall at the weld may be another than the one read.
pub fn flat_thickness(body: &Body) -> Option<f64> {
    let thick = plate_thickness(body)?;
    let side = *two_largest(body).first()?;
    let normal = body.face_plane_normal(side).ok().flatten()?.value;
    let [low, high] = levels_along_direction(body, body.planar_face(side)?.origin, normal.into()).ok()?;
    let through = high - low;
    // (to a millionth: a plate that lies at a slant reads 7.999999999)
    ((through - thick).abs() < TOUCH).then(|| (through * 1e6).round() / 1e6)
}
