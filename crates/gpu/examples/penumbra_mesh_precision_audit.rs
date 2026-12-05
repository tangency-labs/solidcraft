//! Read-only scan of a saved SolidCraft scene in two candidate numeric frames.
use serde_json::json;
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront::packing_audit::{Finding, inspect};
use solidcraft_kernel_api::Vec3;
use std::{collections::BTreeMap, error::Error, fs};

fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 {
        return Err("usage: penumbra_mesh_precision_audit DESIGN SHOT".into());
    }
    let before = fs::read(&args[0])?;
    let shot = args[1].to_str().ok_or("invalid shot name")?;
    let mut s = Session::new(solidcraft_io::read_design(&before)?);
    let response = s.execute("render.settings.get", &json!({"name":shot}))?;
    let [x, y, z] =
        serde_json::from_value::<[f64; 3]>(response["setup"]["camera"]["target"].clone())?;
    let capture = product_scene::extract(&s)?;
    let mut preferred = BTreeMap::<Finding, u64>::new();
    let mut document = BTreeMap::<Finding, u64>::new();
    let mut examples = Vec::new();
    for (body_index, body) in capture.meshes.iter().enumerate() {
        for (tri, t) in body.mesh.triangles.iter().enumerate() {
            let at = |i| {
                body.mesh
                    .positions
                    .get(i as usize)
                    .copied()
                    .ok_or("out of range mesh index")
            };
            let points = [at(t[0])?, at(t[1])?, at(t[2])?];
            let a = inspect(points, Vec3::new(x, y, z));
            let b = inspect(points, Vec3::ZERO);
            *preferred.entry(a).or_default() += 1;
            *document.entry(b).or_default() += 1;
            if a != Finding::Sound || b != Finding::Sound {
                // Keep bounded examples, preferring actual failures over warnings;
                // do not emit source mesh positions.
                let severe = |f| !matches!(f, Finding::Sound | Finding::AreaVectorDistorted);
                let priority = severe(a) || severe(b);
                if examples.len() < 24 {
                    examples.push((priority, body_index, tri, a, b));
                } else if priority {
                    if let Some(slot) = examples.iter_mut().rev().find(|r| !r.0) {
                        *slot = (priority, body_index, tri, a, b);
                    }
                }
            }
        }
    }
    assert_eq!(before, fs::read(&args[0])?);
    let limited_examples = examples.into_iter().map(|(_, body, facet, camera, document)| {
        json!({"body_index":body,"body":capture.meshes[body].name,"facet":facet,"camera":camera,"document":document})
    }).collect::<Vec<_>>();
    println!(
        "{}",
        json!({"bodies":capture.meshes.len(),"camera_frame":preferred,
        "document_frame":document,"examples_at_most_24":limited_examples,"source_unchanged":true,
        "scope":"read_only_geometry_not_optical_or_job_admission"})
    );
    Ok(())
}
