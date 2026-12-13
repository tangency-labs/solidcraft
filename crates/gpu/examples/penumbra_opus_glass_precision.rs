//! ContactIndex scale qualification over the exact retained FP32 Opus shells.
//! This is the self-contact phase only; not full topology or optical admission.
use serde_json::{Value, json};
use solidcraft_engine::{Session, product_scene};
use solidcraft_geom::MeshGeom;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::optical_boundary::forbidden_contact;
use std::{error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() != 4 {
        return Err("usage: penumbra_opus_contact_probe OPUS.sc MASTER.json NEW_OUT_DIR".into());
    }
    let bytes = fs::read(&a[1])?;
    assert!(bytes.len() <= 64 << 20);
    let mut s = Session::new(solidcraft_io::read_design(&bytes)?);
    let original = s.doc.to_json();
    let inv = s.execute("render.scene", &json!({}))?;
    let meshes = product_scene::extract(&s)?;
    let rows = inv["bodies"].as_array().ok_or("inventory")?;
    assert_eq!(rows.len(), 511);
    let scene: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    let optics = scene["setup"]["optics"].as_array().ok_or("optics")?;
    assert_eq!(optics.len(), 30);
    let mut reports = Vec::new();
    for binding in optics {
        let target = &binding["target"];
        let (i, row) = rows.iter().enumerate().find(|(_, x)| x["stable_target"] == *target).ok_or("native optical target")?;
        assert_eq!(rows.iter().filter(|x| x["stable_target"] == *target).count(), 1);
        let name = row["name"].as_str().ok_or("native title")?;
        let count = row["triangles"].as_u64().ok_or("native count")?;
        if name != "M2 - five-side smoked filter" && !(name.contains("five") && name.contains("filter")) {
            continue;
        }
        let body = &meshes.meshes[i];
        assert_eq!(body.name, name);
        assert_eq!(count, body.mesh.triangles.len() as u64);
        let bounds = body.mesh.bounds();
        let center = (bounds.min + bounds.max) * 0.5;
        let rebased: Vec<_> = body
            .mesh
            .positions
            .iter()
            .map(|&p| {
                let p = p - center;
                Vec3::new(p.x as f32 as f64, p.y as f32 as f64, p.z as f32 as f64)
            })
            .collect();
        let tris: Vec<_> = body.mesh.triangles.iter().map(|t| t.map(|j| rebased[j as usize])).collect();
        assert_eq!(tris.len(), 50);
        let pair = [25, 46];
        let world = pair.map(|i| body.mesh.triangles[i].map(|j| body.mesh.positions[j as usize]));
        let centered = world.map(|p| p.map(|x| x - center));
        let packed = pair.map(|i| tris[i]);
        let decide = |[a, b]: [[Vec3; 3]; 2]| forbidden_contact(a, b, true);
        reports.push(json!({"name":name,"target":target,"pair":pair,"center_world_mm":center,"world_f64":world,
            "centered_f64":centered,"centered_f32":packed,"contact_world_f64":decide(world),
            "contact_centered_f64":decide(centered),"contact_centered_f32":decide(packed)}));
    }
    assert_eq!(reports.len(), 1);
    assert_eq!(s.doc.to_json(), original);
    let out = Path::new(&a[3]);
    fs::create_dir(out)?;
    fs::write(out.join("index-proof.json"), serde_json::to_vec_pretty(&reports)?)?;
    println!("{}", serde_json::to_string(&reports)?);
    Ok(())
}
