//! The print bridge, the first kind of manufacturing intent (FDM): a one-layer floor in a hole
//! that would print unsupported (a counterbore printed upside down, a hole opening onto a ledge
//! above, the round roof of a horizontal hole). The search is exact geometry
//! ([`solidcraft_kernel::print_bridges`]) along the design's print direction; the floor is the
//! layer height thick and sits exactly on the step plane (or at the roof's strip plane). An
//! item is held by the exact name of the hole's wall face. The model never holds a floor: the
//! view draws it as an overlay and an STL or 3MF export adds it to its own copy.

use std::sync::Arc;

use solidcraft_doc::{Document, FabricationMode, FdmSettings};
use solidcraft_io::Format;
use solidcraft_kernel::api::hole_stacks::{Finding, Kind};

use super::{Ctx, Entry, ExportCopy, IntentKind, OverlayShape, Suggestion};

/// The kind's id in the design file and the commands.
pub const ID: &str = "print_bridge";

/// Print bridges.
pub struct PrintBridge;

/// Millimetres to a nanometre (and no negative zero): readable output.
fn round(x: f64) -> f64 {
    (x * 1e6).round() / 1e6 + 0.0
}

/// STL and 3MF: the formats a printer is fed from.
pub(crate) fn is_printed_mesh(format: Format) -> bool {
    matches!(format, Format::StlBinary | Format::StlAscii | Format::ThreeMf | Format::ThreeMfTagged)
}

impl IntentKind for PrintBridge {
    fn id(&self) -> &'static str {
        ID
    }

    fn modes(&self) -> &'static [FabricationMode] {
        &[FabricationMode::Fdm]
    }

    fn detect(&self, cx: &Ctx) -> Result<Vec<Suggestion>, String> {
        let fdm = &cx.doc.manufacturing_intent.fdm;
        FdmSettings::check(fdm.direction, fdm.layer_height).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for b in &cx.state.bodies {
            if b.body.is_mesh() {
                continue;
            }
            let found = solidcraft_kernel::print_bridges(b.body.record(), fdm.direction).map_err(|e| e.to_string())?;
            let names = solidcraft_doc::naming::face_names(b);
            let name = |i: usize| names.get(i).map(|n| solidcraft_doc::naming::strip_piece(n).to_string());
            for f in found {
                let (Some(wall), Some(face)) = (name(f.wall), name(f.face)) else { continue };
                let step = f.kind == Kind::Step;
                let (target, faces) = if step { (vec![wall, face], vec![f.wall, f.face]) } else { (vec![wall], vec![f.wall]) };
                out.push(Suggestion {
                    instance: b.name.clone(),
                    body: b.definition_name().to_string(),
                    target,
                    faces,
                    variant: if step { "step" } else { "roof" }.to_string(),
                    at: Some([round(f.plane.origin.x), round(f.plane.origin.y), round(f.plane.origin.z)]),
                    radius_mm: Some(round(f.radius)),
                    data: Arc::new(f),
                });
            }
        }
        Ok(out)
    }

    fn overlay(&self, cx: &Ctx, entry: &Entry) -> Vec<OverlayShape> {
        let Some(shape) = entry.data::<Finding>() else { return Vec::new() };
        let layer = cx.doc.manufacturing_intent.fdm.layer_height;
        if shape.room.is_some_and(|room| layer >= room) {
            return Vec::new();
        }
        let Ok(bodies) = solidcraft_kernel::extrude(&shape.plane, std::slice::from_ref(&shape.profile), 0.0, layer) else { return Vec::new() };
        let mut triangles = Vec::new();
        for body in bodies {
            let mesh = solidcraft_doc::ModelBody::new("Print bridge".into(), body, 0).mesh();
            triangles.extend(mesh.triangles.iter().filter_map(|t| mesh.tri(t)).map(|[a, b, c]| [[a.x, a.y, a.z], [b.x, b.y, b.z], [c.x, c.y, c.z]]));
        }
        if triangles.is_empty() { Vec::new() } else { vec![OverlayShape::Triangles(triangles)] }
    }

    fn apply_on_copy(&self, doc: &Document, _mode: FabricationMode, entries: &[&Entry], format: Format, copy: &mut ExportCopy) {
        if !is_printed_mesh(format) {
            return;
        }
        let layer = doc.manufacturing_intent.fdm.layer_height;
        for e in entries {
            let Some(shape) = e.data::<Finding>() else { continue };
            let wall = e.target.first().map_or("", String::as_str);
            if let Some(room) = shape.room.filter(|room| layer >= *room) {
                copy.warn(format!(
                    "`{}`: no print bridge in the horizontal hole at `{wall}`: the layer height {layer} mm does not fit inside it ({} mm of room)",
                    e.instance,
                    round(room)
                ));
                continue;
            }
            match solidcraft_kernel::extrude(&shape.plane, std::slice::from_ref(&shape.profile), 0.0, layer) {
                Ok(made) => {
                    for body in made {
                        copy.add_body(&e.instance, "Print bridge", body);
                    }
                }
                Err(err) => copy.warn(format!("`{}`: no print bridge at `{wall}`: {err}", e.instance)),
            }
        }
    }
}
