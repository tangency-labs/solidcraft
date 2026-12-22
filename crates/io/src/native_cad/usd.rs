//! OpenUSD (`.usd`, `.usda`, `.usdc`, `.usdz`) through cadmpeg's USD codec, both ways.
//!
//! Export ([`super::export`]): the design is written by `crates/cadmpeg` into cadmpeg's neutral model
//! ([`solidcraft_cadmpeg::export`]: components, placements, bodies with their exact B-rep and the
//! mesh SolidCraft draws them with, and their looks), and cadmpeg's USD writer writes the model:
//! each component an `Xform` prim named after its occurrence, holding its bodies, each named after
//! it, as the exact B-rep (a `BrepArray` prim) and SolidCraft's `Mesh` of it; a part placed more
//! than once written once under the abstract `Prototypes` prim and referenced at each placement
//! (a part of one body placed so has its body's prim named after the part, as cadmpeg 0.7.0
//! names it). A mesh body, a body whose exact shape cadmpeg's model cannot hold yet, and every
//! body of a meshes-only export (`exact_brep: false`) have their `Mesh` alone, no `BrepArray`;
//! and looks as `UsdPreviewSurface` materials with their colour, opacity, metallic, roughness and
//! index of refraction, a face with a look of its own bound through a `GeomSubset`. The layer is
//! in metres with Z up and says so. SolidCraft's colours are sRGB, and USD's are linear, so the
//! colours are converted on the way.
//!
//! Import (read in `crates/cadmpeg`): cadmpeg reads the layer (text, binary, or the root layer of a
//! package) and composes it within itself. Each mesh becomes a mesh body, and the prim tree becomes components, as a glTF
//! file's node tree does ([`crate::GltfImport`]): a prim placed rigidly is a component, a prim
//! that scales or mirrors is baked into its meshes, and a prim placed again with the same contents
//! is another occurrence of the same component. A material's base colour, opacity, metallic and
//! roughness, or else a constant display colour, give the body's look. What has no mesh (NURBS
//! patches, a B-rep with no mesh, curves, intrinsic shapes such as `Cube`) and references to other
//! files are left out with a warning. The file is untrusted: cadmpeg's service caps bound the
//! decode, and the vertices, triangles, placements, nesting and components read here are capped.

use crate::{GltfImport, MeshFeature, MeshPlan, PlanPlace};

/// File extensions of OpenUSD layers and packages (lower case).
pub const USD_EXTS: [&str; 4] = ["usd", "usda", "usdc", "usdz"];

/// Is this an OpenUSD file name (any case)?
pub fn is_usd_path(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| USD_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// An OpenUSD file (`file` names it) read as mesh bodies and a component plan, and whether the
/// file says its Y axis is up (OpenUSD's default when it says nothing).
pub(super) fn read(bytes: &[u8], file: &str) -> Result<(GltfImport, bool), String> {
    let name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    crate::limits::check(crate::limits::Kind::Step, bytes.len() as u64).map_err(|e| format!("{name}: {e}"))?;
    let options = solidcraft_cadmpeg::ImportOptions { bodies: false, meshes: true, ..super::cadmpeg_options(file) };
    let imported = solidcraft_cadmpeg::import(bytes, solidcraft_cadmpeg::Format::Usd, &options).map_err(|e| e.to_string())?;
    let read = imported.meshes.unwrap_or_else(|| Err(format!("{name}: no meshes were read")))?;
    let plan = MeshPlan {
        slots: read.slots,
        places: read.places.into_iter().map(|p| PlanPlace { slot: p.slot, parent: p.parent, transform: p.transform, name: None }).collect(),
        bodies: read.bodies,
    };
    let kind = solidcraft_doc::FeatureKind::MeshImport { file: name.clone(), meshes: read.meshes.clone() };
    let feature_name = match read.meshes.as_slice() {
        [only] if !only.name.trim().is_empty() => only.name.clone(),
        _ => read.stem,
    };
    let feature = MeshFeature {
        name: feature_name,
        body_names: read.meshes.iter().map(|m| m.name.clone()).collect(),
        kind,
        warnings: read.warnings,
        looks: Vec::new(),
    };
    Ok((GltfImport { feature, plan, looks: read.looks }, read.y_up))
}

#[cfg(test)]
#[path = "usd_tests.rs"]
mod tests;
