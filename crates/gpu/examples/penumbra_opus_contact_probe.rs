//! ContactIndex scale qualification over the exact retained FP32 Opus shells.
//! This is the self-contact phase only; not full topology or optical admission.
use serde_json::{Value, json};
use solidcraft_engine::{Session, product_scene};
use solidcraft_geom::MeshGeom;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    job::CancelToken,
    optical_boundary::{ContactIndex, forbidden_contact},
};
use std::{error::Error, fs, path::Path, time::Instant};

fn check(tris: &[[Vec3; 3]], cancel: &CancelToken) -> Result<Value, Box<dyn Error>> {
    const MAX_STEPS: u64 = 5_000_000;
    let begin = Instant::now();
    let bytes = ContactIndex::required_bytes(tris.len())?;
    let mut index = ContactIndex::new(tris.len())?;
    let mut build = 0_u64;
    while !index.step(|i| tris.get(i).copied(), cancel)? {
        build += 1;
        if build > MAX_STEPS {
            return Err("bounded optical index build exhausted".into());
        }
    }
    let mut visited = 0_u64;
    let mut narrow = 0_u64;
    let mut first = None;
    'outer: for (i, &a) in tris.iter().enumerate() {
        let mut q = index.query(a)?;
        loop {
            visited += 1;
            if visited > MAX_STEPS {
                return Err("bounded optical candidate traversal exhausted".into());
            }
            let Some(entry) = index.query_step(&mut q, cancel)? else { break };
            let Some(j) = entry.filter(|j| *j > i) else { continue };
            narrow += 1;
            let b = *tris.get(j).ok_or("contact index ordinal invalid")?;
            if forbidden_contact(a, b, true) {
                first = Some(json!({"triangle_indices":[i,j],"packed_camera_relative_vertices":[a,b]}));
                break 'outer;
            }
        }
    }
    let brute =
        if tris.len() <= 128 { Some(tris.iter().enumerate().any(|(i, &a)| tris[..i].iter().any(|&b| forbidden_contact(a, b, true)))) } else { None };
    if let Some(value) = brute {
        assert_eq!(value, first.is_some());
    }
    Ok(json!({"contact_candidate_index_bytes":bytes,"build_steps":build,"query_steps":visited,"exact_triangle_pair_predicates":narrow,
              "all_pairs_upper_count":tris.len()*(tris.len()-1)/2,"first_forbidden_contact":first,"brute_force_outcome":brute,
              "wall_ms":begin.elapsed().as_secs_f64()*1000.,"full_optical_admission":false}))
}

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
    let cancel = CancelToken::default();
    let mut reports = Vec::new();
    for binding in optics {
        let target = &binding["target"];
        let (i, row) = rows.iter().enumerate().find(|(_, x)| x["stable_target"] == *target).ok_or("native optical target")?;
        assert_eq!(rows.iter().filter(|x| x["stable_target"] == *target).count(), 1);
        let name = row["name"].as_str().ok_or("native title")?;
        let count = row["triangles"].as_u64().ok_or("native count")?;
        if count > 128 && !["Glass - smoked rounded toroid", "Glass - clear calibration sphere", "S2 - amber solid ellipsoid"].contains(&name) {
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
        let mut r = check(&tris, &cancel)?;
        r["target"] = target.clone();
        r["triangles"] = json!(count);
        r["camera_relative_anchor_world_mm"] = json!(center);
        reports.push(r);
    }
    assert_eq!(s.doc.to_json(), original);
    let out = Path::new(&a[3]);
    fs::create_dir(out)?;
    fs::write(out.join("index-proof.json"), serde_json::to_vec_pretty(&reports)?)?;
    println!("{}", serde_json::to_string(&reports)?);
    Ok(())
}
