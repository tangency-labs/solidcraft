//! Generic disposable coupon for future projected layered-aging qualification.
//! The default mode validates real production inputs without a GPU. An
//! explicit native-admission mode only checks gates; an independent render
//! mode exercises the currently admitted stock uncoated projection path.
use solidcraft_geom::{Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{
        CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase,
        aging::{AgingKind, AgingLayer, AgingStack, BodyName, BodyTarget, SurfaceClass},
        textures::{
            BaseColorMode, PlanarFrame, RuntimeTextures, TextureBinding, TextureMap, sample_map,
        },
    },
    texture_input::MapRole,
};
use solidcraft_viewport::{Camera, clear_coat::ClearCoat, surface::OpaqueSurface};
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

// 4×1 sRGB-file RGB PNG, no profile: channel bytes [0,128,255,255].
// Role::Metallic treats the source as linear data, not linearized color.
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 118, 94, 152, 154, 0, 0, 0, 21, 73, 68, 65, 84, 120, 218, 99, 96, 96, 96, 104, 104, 104,
    248, 255, 255, 255, 255, 255, 255, 1, 32, 248, 7, 123, 220, 146, 209, 65, 0, 0, 0, 0, 73, 69,
    78, 68, 174, 66, 96, 130,
];

const SPLIT: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 118, 94, 152, 154, 0, 0, 0, 21, 73, 68, 65, 84, 120, 218, 99, 100, 96, 96, 96, 96, 96,
    248, 255, 255, 63, 3, 3, 3, 0, 15, 11, 2, 255, 69, 117, 100, 52, 0, 0, 0, 0, 73, 69, 78, 68,
    174, 66, 96, 130,
];
const ZERO: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 118, 94, 152, 154, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 96, 64, 2, 0, 0, 13, 0, 1,
    163, 226, 248, 25, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
const ONE: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 118, 94, 152, 154, 0, 0, 0, 15, 73, 68, 65, 84, 120, 218, 99, 252, 255, 255, 63, 3, 12,
    0, 0, 32, 249, 2, 255, 53, 2, 132, 38, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn scene(weight: f64, coated: bool) -> Result<ProductScene> {
    let mesh = Mesh {
        positions: vec![
            Vec3::ZERO,
            Vec3::new(80., 0., 0.),
            Vec3::new(80., 30., 0.),
            Vec3::new(0., 30., 0.),
        ],
        normals: vec![Vec3::Z; 4],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        tri_face: vec![0, 0],
        ..Default::default()
    };
    let surface = OpaqueSurface::new(Vec3::new(0.75, 0.35, 0.15), weight, 0.46, 1.52)?;
    let surface = if coated {
        surface.with_clear_coat(ClearCoat::new(0.65, 0.24, 1.49)?)
    } else {
        surface
    };
    Ok(ProductScene {
        bounds: mesh.bounds(),
        meshes: vec![ProductMesh {
            name: "Projected aging coupon".into(),
            color: [128; 3],
            mesh: Arc::new(mesh),
            opacity: 1.,
            surface: Some(surface),
            transmission: None,
            faces: vec![],
        }],
    })
}

fn fixture(reverse: bool, encoded: &[u8]) -> Result<(Arc<RuntimeTextures>, AgingStack)> {
    let binding = TextureBinding {
        body_index: 0,
        body_name: "Projected aging coupon".into(),
        frame: PlanarFrame {
            origin: [0.; 3],
            u: [80., 0., 0.],
            v: [0., 30., 0.],
        },
        normal_strength: 0.,
        base_color: None,
        normal: None,
        roughness: None,
        metallic: Some(TextureMap::new(encoded.to_vec(), MapRole::Metallic)?),
        base_color_mode: BaseColorMode::Modulate,
        flip_v: false,
    };
    let target = Some(BodyTarget {
        body_index: 0,
        body_name: BodyName::new("Projected aging coupon")?,
    });
    let worn = AgingLayer {
        target,
        strength: 0.9,
        coverage: 1.,
        surface_class: SurfaceClass::Metal,
        metallic: 0.,
        ..AgingLayer::preset(AgingKind::Patina)
    };
    let polish = AgingLayer {
        target,
        strength: 0.75,
        coverage: 1.,
        surface_class: SurfaceClass::Metal,
        metallic: 1.,
        ..AgingLayer::preset(AgingKind::Dust)
    };
    let mut aging = AgingStack::default();
    for layer in if reverse {
        [polish, worn]
    } else {
        [worn, polish]
    } {
        aging.push(layer)?;
    }
    Ok((Arc::new(RuntimeTextures::new(vec![binding])?), aging))
}

fn checked_input() -> Result<(Arc<RuntimeTextures>, AgingStack)> {
    let (maps, aging) = fixture(false, PNG)?;
    let (_, reversed) = fixture(true, PNG)?;
    let target = scene(0.5, true)?;
    maps.validate_scene(&target)?;
    aging.validate_penumbra_scene(&target)?;
    let binding = &maps.bindings()[0];
    let map = binding.metallic.as_ref().ok_or("missing metallic input")?;
    let pixels = map.decode(&CancelToken::default())?;
    for (x, value) in [(10., 0.), (30., 128. / 255.), (50., 1.)] {
        let uv = binding.uv(Vec3::new(x, 15., 0.))?;
        let actual = sample_map(&pixels, map.dimensions(), uv)?;
        assert!(actual.into_iter().all(|c| (c - value).abs() < 1e-7));
        assert_eq!(
            actual,
            sample_map(
                &pixels,
                map.dimensions(),
                binding.uv(Vec3::new(x + 80., 15., 0.))?
            )?
        );
    }
    let f = aging.gpu_layers([40., 15., 0.])?;
    let r = reversed.gpu_layers([40., 15., 0.])?;
    assert_eq!([f[0], f[1]], [r[1], r[0]]);
    assert_ne!(f[0], f[1]);
    Ok((maps, aging))
}

fn image_request() -> ImageRequest {
    ImageRequest {
        width: 96,
        height: 64,
        transparent_background: true,
        background: [0; 3],
        studio_weights: None,
        environment: None,
        textures: None,
        integrator: Default::default(),
        raytrace: None,
        camera: Camera {
            target: Vec3::new(40., 15., 0.),
            yaw: 0.,
            pitch: 1.55,
            distance: 120.,
            fov: 1.,
            ..Default::default()
        },
    }
}

fn render_stock(out: &Path) -> Result<()> {
    fs::create_dir(out)?;
    let host = wavefront::tiled_final_host()?;
    let (split, forward) = fixture(false, SPLIT)?;
    let (_, reverse) = fixture(true, SPLIT)?;
    let (zero, _) = fixture(false, ZERO)?;
    let (one, _) = fixture(false, ONE)?;
    let off = AgingStack::default();
    let options: JobOptions = serde_json::from_value(serde_json::json!({
        "samples":16, "max_depth":1, "seed":2627, "linear_exr":true,
        "lighting":{"environment":[0,0,0],"directional_lights":[
            {"direction":[0.27,0.24,0.93],"color":[1.,1.,1.],"intensity":1.0}
        ]}
    }))?;
    for (serial, (name, textures, aging)) in [
        ("zero", zero, off),
        ("one", one, off),
        ("split", split.clone(), off),
        ("forward", split.clone(), forward),
        ("reverse", split.clone(), reverse),
        ("repeat", split, forward),
    ]
    .into_iter()
    .enumerate()
    {
        let request = ImageRequest {
            textures: Some(textures),
            ..image_request()
        };
        let job = host.submit_with_options(
            JobId {
                session: 2748,
                serial: serial as u64 + 1,
                generation: 1,
            },
            1,
            scene(1., false)?,
            request,
            JobOptions { aging, ..options },
        )?;
        let done = job.wait_timeout(Duration::from_secs(30))?;
        if done.progress.phase != Phase::Completed {
            return Err(format!("{name}: {:?}", done.error).into());
        }
        let frame = job.frame()?.ok_or("missing native frame")?;
        fs::write(
            out.join(format!("{name}.exr")),
            frame.linear_exr().ok_or("missing master")?,
        )?;
        fs::write(out.join(format!("{name}.png")), frame.png())?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let (maps, aging) = checked_input()?;
    let mut args = std::env::args_os().skip(1);
    let flag = args.next();
    match flag.as_deref().and_then(std::ffi::OsStr::to_str) {
        None => {
            println!(
                "CPU: production texture decode 0/128/255, metric repeat and reversed aging packet passed"
            );
            return Ok(());
        }
        Some("--native-admission") if args.next().is_none() => (),
        Some("--native-render") => {
            let out = args.next().ok_or("provide NEW_DIR for the native render")?;
            if args.next().is_some() { return Err("unexpected native render arguments".into()); }
            return render_stock(Path::new(&out));
        }
        _ => return Err("usage: penumbra_projected_aging_admission [--native-admission | --native-render NEW_DIR]".into()),

    }
    let plain = image_request();
    let mapped = ImageRequest {
        textures: Some(maps),
        ..plain.clone()
    };
    let base = JobOptions {
        samples: 4,
        max_depth: 2,
        linear_exr: true,
        ..Default::default()
    };
    let aged = JobOptions { aging, ..base };
    let layered = wavefront::tiled_final_host_with_layered_metallic()?;
    let stock = wavefront::tiled_final_host()?;
    let prep = |host: &ImageHost, scene, req, options| {
        host.prepare_submission(scene, req, options, None, CancelToken::default())
    };

    // Isolate positive controls from combined refusal; never execute a job.
    drop(prep(&layered, scene(0.5, true)?, plain.clone(), base)?);
    drop(prep(&stock, scene(1., false)?, mapped.clone(), base)?);
    let refuses = |error: Option<solidcraft_render::job::JobError>, message: &str| {
        let error = error.expect("unsupported combination was silently admitted");
        assert_eq!(
            error.code,
            solidcraft_render::job::ErrorCode::InvalidRequest
        );
        assert!(
            error.message.contains(message),
            "unexpected refusal: {error}"
        );
    };
    refuses(
        prep(&layered, scene(0.5, true)?, mapped.clone(), base).err(),
        "does not combine textures",
    );
    refuses(
        prep(&layered, scene(0.5, true)?, plain, aged).err(),
        "cannot evaluate ordered surface aging",
    );
    refuses(
        prep(&layered, scene(0.5, true)?, mapped.clone(), aged).err(),
        "cannot evaluate ordered surface aging",
    );
    refuses(
        prep(&stock, scene(1., true)?, mapped, base).err(),
        "coated conductor requires scalar metallic 1",
    );
    println!(
        "native preflight: independent controls admitted and experimental combinations refused"
    );
    Ok(())
}
