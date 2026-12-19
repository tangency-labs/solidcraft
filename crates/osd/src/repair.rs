use crate::Mesh;
pub use crate::facets::repair::*;
pub fn surface_report(mesh: &Mesh, name: &str, reason: &str) -> serde_json::Value {
    let (open, ambiguous, edges) = edge_defects(mesh);
    let samples: Vec<_> =
        edges.into_iter().map(|[a, b]| format!("({:.3}, {:.3}, {:.3}) – ({:.3}, {:.3}, {:.3})", a[0], a[1], a[2], b[0], b[1], b[2])).collect();
    let mut message = format!("{reason} The source mesh has {open} boundary edges and {ambiguous} edges with ambiguous adjacency or winding.");
    if !samples.is_empty() {
        message.push_str(&format!(" Sample edge endpoints (XYZ in mm): {}", samples.join("; ")));
    }
    serde_json::json!({"subject":name,"severity":"degraded","title":"Retained the source surface","message":message,"code":"preserved_source_surface"})
}
