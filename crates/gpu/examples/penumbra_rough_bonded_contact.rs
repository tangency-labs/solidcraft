//! Native synthetic rough-contact renders and independent energy witnesses.
use serde_json::json;
use solidcraft_geom::{Aabb3, Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
fn cuboid(lo: [f64; 3], hi: [f64; 3], color: [u8; 3]) -> ProductMesh {
    let v = [
        (0, 0, 0),
        (1, 0, 0),
        (1, 1, 0),
        (0, 1, 0),
        (0, 0, 1),
        (1, 0, 1),
        (1, 1, 1),
        (0, 1, 1),
    ]
    .map(|(x, y, z)| {
        let [a, b, c] = std::array::from_fn(|i| if [x, y, z][i] == 0 { lo[i] } else { hi[i] });
        Vec3::new(a, b, c)
    });
    let mut m = Mesh::default();
    for f in [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ] {
        let p = f.map(|i| v[i]);
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalized().unwrap();
        let at = m.positions.len() as u32;
        m.positions.extend(p);
        m.normals.extend([n; 3]);
        m.triangles.push([at, at + 1, at + 2]);
        m.tri_face.push(0);
    }
    ProductMesh {
        name: "Synthetic aligned box".into(),
        mesh: Arc::new(m),
        color,
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: vec![],
    }
}
fn scene(stop: Option<ProductMesh>, reverse: bool, ior: f64, absorbing: bool) -> R<ProductScene> {
    let sigma = if absorbing {
        Vec3::new(0.025, 0.015, 0.005)
    } else {
        Vec3::ZERO
    };
    scene_with_sigma(stop, reverse, ior, sigma)
}

fn scene_with_sigma(
    stop: Option<ProductMesh>,
    reverse: bool,
    ior: f64,
    sigma: Vec3,
) -> R<ProductScene> {
    let mut g = cuboid([-24., -8., -16.], [24., 8., 16.], [0; 3]);
    g.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    g.transmission = Some(Transmission::new(sigma, None)?);
    let mut meshes = vec![g];
    meshes.extend(stop);
    if reverse {
        meshes.reverse();
    }
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { meshes, bounds })
}
fn capture(
    h: &ImageHost,
    out: &Path,
    n: u64,
    name: &str,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> R<Vec<u8>> {
    let prep = h.prepare_submission(s, r.clone(), o, None, CancelToken::default())?;
    let task = h.submit_prepared(
        JobId {
            session: 2609,
            serial: n,
            generation: 1,
        },
        1,
        prep,
    )?;
    let st = task.wait_timeout(Duration::from_secs(75))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{name}: {st:?}");
    let res = task.frame()?.ok_or("missing frame")?;
    let exr = res.linear_exr().ok_or("missing linear master")?;
    fs::write(out.join(format!("{name}.exr")), exr)?;
    fs::write(out.join(format!("{name}.png")), res.png())?;
    Ok(exr.to_vec())
}
fn reject(h: &ImageHost, s: ProductScene, r: &ImageRequest, o: JobOptions, needle: &str) -> R<()> {
    let e = h
        .prepare_submission(s, r.clone(), o, None, CancelToken::default())
        .err()
        .ok_or("unexpected admission")?;
    assert!(e.message.contains(needle), "{e:?}");
    Ok(())
}
fn brass_reference(out: &Path) -> R<()> {
    // Measured Cu70Zn30 benchmark reference, not a reconstruction of Opus's
    // unspecified satin-brass alloy. See the independent source checker.
    let n = [0.44462725_f32, 0.46195056, 0.77245783];
    let k = [3.74706175_f32, 3.134618, 2.10671373];
    let ior = 1.51_f32;
    let alpha = 0.32_f32.powi(2);
    let absolute = wavefront::rough_bonded_contact_benchmark_host(
        wavefront::RoughBondConductor::new(n, k, alpha)?,
    )?;
    // The local Fresnel equation depends on relative complex index. Use
    // an index-matched plane to measure the interface alone without slab
    // entry, exit, total internal reflection or repeated bounces.
    let relative = wavefront::rough_bonded_contact_benchmark_host(
        wavefront::RoughBondConductor::new(n.map(|v| v / ior), k.map(|v| v / ior), alpha)?,
    )?;
    let ordinary = wavefront::host()?;
    let options: JobOptions = serde_json::from_value(json!({
        "samples":48,"seed":442,"max_depth":12,"linear_exr":true,
        "lighting":{"environment":[0.85,0.88,0.92]}
    }))?;
    let req = |yaw: f64| -> R<ImageRequest> {
        Ok(serde_json::from_value(json!({
            "width":160,"height":128,"transparent_background":false,"background":[24,29,39],
            "camera":{"target":[0,0,0],"yaw":yaw,"pitch":0.,
                "distance":84.,"fov":0.001}
        }))?)
    };
    fs::create_dir(out)?;
    let normal = req(0.)?;
    let oblique = req(0.42)?;
    let bonded = cuboid([-7., 8., -5.], [7., 12., 5.], [0; 3]);
    capture(
        &ordinary,
        out,
        1,
        "reference-environment",
        scene(None, false, 1., false)?,
        &normal,
        options,
    )?;
    for (serial, name, request) in [
        (2, "relative-normal", &normal),
        (3, "relative-oblique", &oblique),
    ] {
        capture(
            &relative,
            out,
            serial,
            name,
            scene(Some(bonded.clone()), false, 1., false)?,
            request,
            options,
        )?;
    }
    let sigma = Vec3::new(0.0004, 0.00025, 0.0001);
    let scene_for =
        |reverse, sigma| scene_with_sigma(Some(bonded.clone()), reverse, f64::from(ior), sigma);
    let a = capture(
        &absolute,
        out,
        4,
        "s2-parameters-synthetic",
        scene_for(false, sigma)?,
        &normal,
        options,
    )?;
    let b = capture(
        &absolute,
        out,
        5,
        "s2-parameters-synthetic-reordered",
        scene_for(true, sigma)?,
        &normal,
        options,
    )?;
    assert_eq!(a, b, "capture order changed the sampled reference result");
    capture(
        &absolute,
        out,
        6,
        "s2-parameters-synthetic-lossless",
        scene_for(false, Vec3::ZERO)?,
        &normal,
        options,
    )?;
    fs::write(
        out.join("scope.json"),
        serde_json::to_vec_pretty(&json!({
            "dataset":"Querry 1985 Cu70Zn30","source_sha256":"43d00547dd1d9b1bbbf21e7dd887f59fec7325d8d7cbdd4ccc27d0668ae8b60b",
            "wavelength_nm":[656.2725,587.5618,486.1327],"n":n,"k":k,"glass_ior":ior,"alpha":alpha,
            "coefficient_per_mm":[sigma.x,sigma.y,sigma.z],"authored_opus_material":false,"actual_s2_geometry":false
        }))?,
    )?;
    Ok(())
}

// Native render gate for a documented opt-in reference. Its geometry is the
// certified inset-box fixture, not the authored Opus contact pair.
fn bulk_finish_reference(out: &Path) -> R<()> {
    fs::create_dir(out)?;
    let eta = [2.7541554, 2.6111236, 2.3442123];
    let extinction = [3.8322072, 3.6022472, 3.1544778];
    let finish = OpaqueSurface::new(Vec3::new(0.52, 0.53, 0.55), 1.0, 0.53, 1.5)?;
    let material = wavefront::RoughBondConductor::from_bulk_finish(finish, eta, extinction)?;
    let host = wavefront::rough_bonded_contact_benchmark_host(material)?;
    let mut support = cuboid([-7., 8., -5.], [7., 12., 5.], [170, 172, 176]);
    support.surface = Some(finish);
    let req: ImageRequest = serde_json::from_value(json!({
        "width":48,"height":40,"transparent_background":false,"background":[24,29,39],
        "camera":{"target":[0,0,0],"yaw":0.0,"pitch":0.0,"distance":84.0,"fov":0.12}
    }))?;
    let opt: JobOptions = serde_json::from_value(json!({
        "samples":16,"seed":37,"max_depth":12,"linear_exr":true,
        "lighting":{"environment":[0.85,0.88,0.92]}
    }))?;
    let mut changed = support.clone();
    changed.surface = Some(OpaqueSurface::new(
        Vec3::new(0.52, 0.53, 0.55),
        1.0,
        0.61,
        1.5,
    )?);
    reject(
        &host,
        scene(Some(changed), false, 1.54, true)?,
        &req,
        opt,
        "differs from the authored finish",
    )?;
    let first = capture(
        &host,
        out,
        1,
        "bulk-finish-reference",
        scene(Some(support.clone()), false, 1.54, true)?,
        &req,
        opt,
    )?;
    let reverse = capture(
        &host,
        out,
        2,
        "bulk-finish-reordered",
        scene(Some(support), true, 1.54, true)?,
        &req,
        opt,
    )?;
    assert_eq!(first, reverse);
    Ok(())
}

fn main() -> R<()> {
    let arg = std::env::args_os()
        .nth(1)
        .ok_or("usage: penumbra_rough_bonded_contact NEW_OUTPUT_DIR")?;
    let out = Path::new(&arg);
    if std::env::args_os()
        .nth(2)
        .is_some_and(|v| v == "--brass-reference")
    {
        return brass_reference(out);
    }
    if std::env::args_os()
        .nth(2)
        .is_some_and(|v| v == "--bulk-finish-reference")
    {
        return bulk_finish_reference(out);
    }
    fs::create_dir(out)?;
    let bonded = cuboid([-7., 8., -5.], [7., 12., 5.], [0; 3]);
    let descriptor = wavefront::RoughBondConductor::new([0.20, 0.82, 1.35], [3.1, 2.4, 1.9], 0.36)?;
    let rough = wavefront::rough_bonded_contact_benchmark_host(descriptor)?;
    let higher_alpha = wavefront::rough_bonded_contact_benchmark_host(
        wavefront::RoughBondConductor::new([0.20, 0.82, 1.35], [3.1, 2.4, 1.9], 0.72)?,
    )?;
    let different_index = wavefront::rough_bonded_contact_benchmark_host(
        wavefront::RoughBondConductor::new([1.4, 0.36, 0.68], [0.65, 1.6, 2.2], 0.36)?,
    )?;
    let polished = wavefront::conducting_contact_benchmark_host()?;
    let absorption = wavefront::absorbing_contact_benchmark_host()?;
    let ordinary = wavefront::host()?;
    let opt: JobOptions = serde_json::from_value(json!({
        "samples":48, "seed":37, "max_depth":12, "linear_exr":true,
        "lighting":{"environment":[0.85,0.88,0.92]}
    }))?;
    let req = |yaw: f64, wide: bool| -> R<ImageRequest> {
        Ok(serde_json::from_value(json!({
            "width":if wide {256} else {160}, "height":if wide {184} else {128},
            "transparent_background":false, "background":[24,29,39],
            "camera":{"target":[0,0,0],"yaw":yaw,"pitch":0.0,
                      "distance":84.0,"fov":if wide {0.69} else {0.001}}
        }))?)
    };
    let normal = req(0., false)?;
    let oblique = req(0.42, false)?;
    let wide = req(0., true)?;
    reject(
        &ordinary,
        scene(Some(bonded.clone()), false, 1., false)?,
        &normal,
        opt,
        "touching or overlapping",
    )?;
    let enclosed = cuboid([-7., -2., -5.], [7., 2., 5.], [0; 3]);
    reject(
        &rough,
        scene(Some(enclosed), false, 1., false)?,
        &normal,
        opt,
        "requires one exact inset bonded face",
    )?;
    capture(
        &higher_alpha,
        out,
        10,
        "explicit-higher-alpha",
        scene(Some(bonded.clone()), false, 1., false)?,
        &oblique,
        opt,
    )?;
    capture(
        &different_index,
        out,
        11,
        "explicit-different-index",
        scene(Some(bonded.clone()), false, 1., false)?,
        &oblique,
        opt,
    )?;
    let a = capture(
        &rough,
        out,
        1,
        "matched-normal",
        scene(Some(bonded.clone()), false, 1., false)?,
        &normal,
        opt,
    )?;
    let b = capture(
        &rough,
        out,
        2,
        "matched-normal-reordered",
        scene(Some(bonded.clone()), true, 1., false)?,
        &normal,
        opt,
    )?;
    assert_eq!(a, b, "capture order changed the sampled result");
    capture(
        &rough,
        out,
        3,
        "matched-oblique",
        scene(Some(bonded.clone()), false, 1., false)?,
        &oblique,
        opt,
    )?;
    capture(
        &ordinary,
        out,
        4,
        "environment-control",
        scene(None, false, 1., false)?,
        &normal,
        opt,
    )?;
    capture(
        &rough,
        out,
        5,
        "glass-lossless",
        scene(Some(bonded.clone()), false, 1.48, false)?,
        &normal,
        opt,
    )?;
    capture(
        &rough,
        out,
        6,
        "glass-absorbing",
        scene(Some(bonded.clone()), false, 1.48, true)?,
        &normal,
        opt,
    )?;
    capture(
        &rough,
        out,
        7,
        "wide-rough",
        scene(Some(bonded.clone()), false, 1.48, true)?,
        &wide,
        opt,
    )?;
    capture(
        &polished,
        out,
        8,
        "wide-polished",
        scene(Some(bonded.clone()), false, 1.48, true)?,
        &wide,
        opt,
    )?;
    capture(
        &absorption,
        out,
        9,
        "wide-black",
        scene(Some(bonded), false, 1.48, true)?,
        &wide,
        opt,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use solidcraft_gpu::wavefront::RoughBondConductor;

    #[test]
    fn bulk_finish_keeps_roughness_and_rejects_unqualified_layers() {
        use solidcraft_kernel_api::Vec3;
        use solidcraft_viewport::surface::OpaqueSurface;
        let surface = OpaqueSurface::new(Vec3::new(0.4, 0.5, 0.6), 1.0, 0.53, 1.5).unwrap();
        let eta = [2.75, 2.61, 2.34];
        let k = [3.83, 3.60, 3.15];
        let material = RoughBondConductor::from_bulk_finish(surface, eta, k).unwrap();
        assert_eq!(
            material,
            RoughBondConductor::new(eta, k, (0.53f64 * 0.53) as f32).unwrap()
        );
        assert!(
            RoughBondConductor::from_bulk_finish(
                surface.with_metal_energy_compensation(true),
                eta,
                k
            )
            .is_err()
        );
        let mixed = OpaqueSurface::new(Vec3::new(0.4, 0.5, 0.6), 0.95, 0.53, 1.5).unwrap();
        assert!(RoughBondConductor::from_bulk_finish(mixed, eta, k).is_err());
    }

    #[test]
    fn rejects_nonfinite_nonphysical_and_unqualified_parameter_values() {
        for (n, k, alpha) in [
            ([f32::NAN, 0.5, 0.5], [1.; 3], 0.5),
            ([0.; 3], [1.; 3], 0.5),
            ([0.5; 3], [f32::INFINITY, 1., 1.], 0.5),
            ([0.5; 3], [1., 0., 1.], 0.5),
            ([0.5; 3], [1.; 3], 0.),
            ([0.5; 3], [1.; 3], 1.01),
            ([0.5; 3], [1.; 3], f32::NAN),
        ] {
            assert!(RoughBondConductor::new(n, k, alpha).is_err());
        }
        assert!(RoughBondConductor::new([0.01; 3], [0.01; 3], 0.01).is_ok());
        assert!(RoughBondConductor::new([12.; 3], [20.; 3], 1.).is_ok());
    }
}
