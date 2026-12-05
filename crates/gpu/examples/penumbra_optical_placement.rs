//! Native qualification of independent authored shells at their saved placement.
//! No full assembly or companion geometry; isolated diagnostic lighting only.
use serde_json::{Value, json};
use solidcraft_geom::{Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
fn raw_shell(path: &Path, optics: &Value) -> R<(ProductScene, f64)> {
    let n = fs::metadata(path)?.len();
    if !(8 + 13 * 36..=8 + 100000 * 36).contains(&n) || !(n - 8).is_multiple_of(36) {
        return Err("invalid size for retained optical shell".into());
    }
    let bytes = fs::read(path)?;
    if bytes.get(..8) != Some(b"PENCERT1") || n != bytes.len() as u64 {
        return Err("invalid retained Float32 input".into());
    }
    if optics["boundary"] != "closed_mesh"
        || !optics["model"].is_null()
        || !optics["subsurface"].is_null()
        || optics["thickness_mm"].as_f64() != Some(0.)
    {
        return Err("unsupported original optical closure".into());
    }
    let mut m = Mesh::default();
    let mut max = 0.0_f64;
    for row in bytes[8..].chunks_exact(36) {
        let q = |j: usize| {
            f64::from(f32::from_le_bytes(
                row[4 * j..4 * j + 4].try_into().unwrap(),
            ))
        };
        let t: [Vec3; 3] = std::array::from_fn(|i| Vec3::new(q(3 * i), q(3 * i + 1), q(3 * i + 2)));
        for p in t {
            if ![p.x, p.y, p.z].into_iter().all(f64::is_finite) {
                return Err("nonfinite retained geometry".into());
            }
            max = max.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
        }
        let norm = (t[1] - t[0])
            .cross(t[2] - t[0])
            .normalized()
            .ok_or("retained triangle collapsed")?;
        let i = m.positions.len() as u32;
        m.positions.extend(t);
        m.triangles.push([i, i + 1, i + 2]);
        m.normals.extend([norm; 3]);
        m.tri_face.push(0);
    }
    let [x, y, z]: [f64; 3] = serde_json::from_value(optics["absorption_per_mm"].clone())?;
    let ior = optics["ior"].as_f64().ok_or("invalid authored IOR")?;
    let shadow = optics["shadow_transmission"]
        .as_bool()
        .ok_or("invalid authored shadow flag")?;
    let bounds = m.bounds();
    let m = ProductMesh {
        name: "Original isolated optical shell".into(),
        mesh: Arc::new(m),
        color: [64, 68, 72],
        opacity: 1.,
        surface: Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?),
        faces: vec![],
        transmission: Some(
            Transmission::new(Vec3::new(x, y, z), None)?.with_shadow_transmission(shadow),
        ),
    };
    Ok((
        ProductScene {
            meshes: vec![m],
            bounds,
        },
        max,
    ))
}

fn render(
    h: &solidcraft_render::job::ImageHost,
    s: ProductScene,
    req: &ImageRequest,
    opts: JobOptions,
    out: &Path,
    stem: &str,
    serial: u64,
) -> R<Vec<u8>> {
    let p = h.prepare_submission(s, req.clone(), opts, None, CancelToken::default())?;
    let task = h.submit_prepared(
        JobId {
            session: 2609,
            serial,
            generation: 1,
        },
        1,
        p,
    )?;
    let st = task.wait_timeout(Duration::from_secs(90))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{st:?}");
    let result = task.frame()?.ok_or("missing render result")?;
    fs::write(out.join(format!("{stem}.png")), result.png())?;
    let exr = result.linear_exr().ok_or("missing linear master")?;
    fs::write(out.join(format!("{stem}.exr")), exr)?;
    Ok(exr.to_vec())
}

fn reject(
    h: &solidcraft_render::job::ImageHost,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
    needle: &str,
) -> R<()> {
    let err = h
        .prepare_submission(s, r.clone(), o, None, CancelToken::default())
        .err()
        .ok_or("combined control unexpectedly admitted")?;
    assert!(err.message.contains(needle), "{err}");
    Ok(())
}

fn main() -> R<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let combined = args.len() == 4 && args[3] == "--combined";
    if args.len() != 3 && !combined {
        return Err(
            "usage: penumbra_optical_placement PRIVATE_RETAINED SAVED_SHOT.json NEW_OUT [--combined]".into(),
        );
    }
    let out = Path::new(&args[2]);
    fs::create_dir(out)?;
    let shot: Value = serde_json::from_slice(&fs::read(&args[1])?)?;
    let setup = &shot["setup"];
    // Prepared payloads already subtract the exact authored target. The
    // direction, distance, FOV, roll and up vector remain authored.
    let mut c = setup["camera"].clone();
    c["target"] = json!([0., 0., 0.]);
    let req: ImageRequest =
        serde_json::from_value(json!({"width":384,"height":216,"background":[18,23,31],
        "transparent_background":false,"camera":c}))?;
    let opts: JobOptions = serde_json::from_value(
        json!({"samples":24,"seed":37,"max_depth":12,"linear_exr":true,
        "lighting":{"environment":[0.16,0.22,0.31],"directional_lights":[{"direction":[0.30,-0.90,0.32],"color":[1.0,0.96,0.87],"intensity":3.35}]}}),
    )?;
    let optics = setup["optics"]
        .as_array()
        .ok_or("missing optical bindings")?;
    if optics.is_empty() || optics.len() > 32 {
        return Err("optical placement fixture input count".into());
    }
    let inventory: Value = serde_json::from_slice(&fs::read(
        Path::new(&args[0]).join("private-manifest.json"),
    )?)?;
    let ids = inventory
        .as_array()
        .ok_or("missing private stable-target binding")?;
    if ids.len() != optics.len()
        || !ids
            .iter()
            .zip(optics)
            .all(|(m, o)| m["stable_target"] == o["target"])
    {
        return Err("retained payload binding does not match shot".into());
    }
    let h = wavefront::extended_optical_placement_benchmark_host()?;
    let mut accepted = Vec::new();
    let mut original = Vec::new();
    let mut excluded = 0;
    for (i, binding) in optics.iter().enumerate() {
        let (s, max) = raw_shell(
            &Path::new(&args[0]).join(format!("shell-{i:02}.world32")),
            &binding["optics"],
        )?;
        let n = s.meshes[0].mesh.triangles.len();
        if n != ids[i]["triangles"]
            .as_u64()
            .ok_or("missing triangle count")? as usize
        {
            return Err("retained payload triangle mismatch".into());
        }
        if combined {
            original.push(s.meshes[0].clone());
        }
        match h.prepare_submission(s.clone(), req.clone(), opts, None, CancelToken::default()) {
            Ok(_) => {
                println!("prepare\t{i}\t{n}\t{max:.6}\taccepted");
                if combined || max > 256. {
                    accepted.push((i, max, n, s));
                }
            }
            Err(e) => {
                println!("prepare\t{i}\t{n}\t{max:.6}\t{}", e.message);
                if combined {
                    if n != 50
                        || !e
                            .message
                            .contains("self-intersection or non-topological contact")
                    {
                        return Err("combined fixture refuses any excluded body other than the known invalid topology class".into());
                    }
                    excluded += 1;
                }
            }
        }
    }
    if combined {
        // Diagnostic subset, never a fallback in the renderer. Insist that
        // all 30 originals together fail, and then explicitly compare the
        // 29 already individually validated optical bodies only.
        if original.len() != 30 || accepted.len() != 29 || excluded != 1 {
            return Err(
                "combined fixture expects exactly 30 original shells and one explicit rejection"
                    .into(),
            );
        }
        let combine = |meshes: Vec<ProductMesh>| {
            let bounds = meshes.iter().fold(solidcraft_geom::Aabb3::EMPTY, |b, m| {
                b.union(&m.mesh.bounds())
            });
            ProductScene { meshes, bounds }
        };
        let combined_host = wavefront::combined_optical_placement_benchmark_host()?;
        reject(
            &combined_host,
            combine(original),
            &req,
            opts,
            "self-intersection or non-topological contact",
        )?;
        let meshes: Vec<_> = accepted
            .iter()
            .map(|(_, _, _, s)| s.meshes[0].clone())
            .collect();
        let triangles: usize = meshes.iter().map(|m| m.mesh.triangles.len()).sum();
        if triangles != 192148 {
            return Err("combined fixture triangle inventory drift".into());
        }
        let reference = combine(meshes.clone());
        reject(&h, reference.clone(), &req, opts, "geometry")?;
        let mut duplicate = meshes.clone();
        let smallest = meshes
            .iter()
            .min_by_key(|m| m.mesh.triangles.len())
            .unwrap()
            .clone();
        duplicate.push(smallest);
        reject(
            &combined_host,
            combine(duplicate),
            &req,
            opts,
            "touching or overlapping",
        )?;
        let finite: JobOptions = serde_json::from_value(
            json!({"samples":24,"seed":37,"max_depth":12,"linear_exr":true,
            "lighting":{"environment":[0.16,0.22,0.31],"punctual_lights":[{
                "position_mm":[0,-1420,0],"color":[1.,1.,1.],"intensity":1.,
                "reference_distance_mm":20.,"minimum_distance_mm":1.
            }]}}),
        )?;
        reject(
            &combined_host,
            reference.clone(),
            &req,
            finite,
            "directional only",
        )?;
        let first = render(
            &combined_host,
            reference,
            &req,
            opts,
            out,
            "valid-optics",
            101,
        )?;
        let second = render(
            &combined_host,
            combine(meshes.into_iter().rev().collect()),
            &req,
            opts,
            out,
            "valid-optics-reordered",
            102,
        )?;
        assert!(
            first == second,
            "combined raw output changed with capture ordering"
        );
        assert_eq!(
            fs::read(out.join("valid-optics.png"))?,
            fs::read(out.join("valid-optics-reordered.png"))?
        );
        println!("combined\t29\t{triangles}\t{excluded}\tcapture_order_exact");
        return Ok(());
    }
    accepted.sort_by(|a, b| b.1.total_cmp(&a.1));
    if accepted.len() < 2 {
        return Err("expected at least two eligible wider retained shells".into());
    }
    let arm = [
        &accepted[0],
        accepted.iter().skip(1).max_by_key(|r| r.2).unwrap(),
    ];
    for (k, (i, max, n, s)) in arm.into_iter().enumerate() {
        // The farthest shell and the densest eligible shell are kept in the
        // original positions. Use separate serial IDs even if repeated.
        let p = h.prepare_submission(s.clone(), req.clone(), opts, None, CancelToken::default())?;
        let task = h.submit_prepared(
            JobId {
                session: 2609,
                serial: (k + 1) as u64,
                generation: 1,
            },
            1,
            p,
        )?;
        let st = task.wait_timeout(Duration::from_secs(90))?;
        assert_eq!(st.progress.phase, Phase::Completed, "{st:?}");
        let result = task.frame()?.ok_or("missing render result")?;
        fs::write(out.join(format!("isolated-{k}.png")), result.png())?;
        fs::write(
            out.join(format!("isolated-{k}.exr")),
            result.linear_exr().ok_or("missing linear master")?,
        )?;
        println!("render\t{k}\t{i}\t{n}\t{max:.6}");
    }
    Ok(())
}
