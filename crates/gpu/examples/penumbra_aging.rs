//! Native ordered-aging acceptance with two parts and an unaffected passive stage.
use solidcraft_geom::{Aabb3, Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{
        ErrorCode, ImageRequest, JobId, JobOptions, Phase,
        aging::{AgingKind, AgingLayer, AgingStack, BodyName, BodyTarget},
    },
};
use solidcraft_viewport::Camera;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};

fn main() -> Result<(), Box<dyn Error>> {
    let output = std::env::args_os()
        .nth(1)
        .ok_or("usage: penumbra_aging NEW_DIR")?;
    let out = Path::new(&output);
    fs::create_dir(out)?;
    let mut scene = ProductScene {
        meshes: vec![],
        bounds: Aabb3::EMPTY,
    };
    for (name, x) in [
        ("Target", -24.),
        ("Reference", 24.),
        ("__render_stage__/passive", 0.),
    ] {
        let center = if x == 0. { -28. } else { 6. };
        let z = if x == 0. { -5. } else { 0. };
        let mesh = Mesh {
            positions: vec![
                Vec3::new(x - 17., center - 9., z),
                Vec3::new(x + 17., center - 9., z),
                Vec3::new(x + 17., center + 9., z),
                Vec3::new(x - 17., center + 9., z),
            ],
            normals: vec![Vec3::Z; 4],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            tri_face: vec![0, 0],
            ..Default::default()
        };
        scene.bounds = scene.bounds.union(&mesh.bounds());
        scene.meshes.push(ProductMesh {
            name: name.into(),
            mesh: Arc::new(mesh),
            color: [139, 154, 172],
            opacity: 1.,
            surface: None,
            transmission: None,
            faces: vec![],
        });
    }
    let req = ImageRequest {
        width: 93,
        height: 73,
        transparent_background: true,
        background: [0; 3],
        studio_weights: None,
        environment: None,
        textures: None,
        integrator: Default::default(),
        raytrace: None,
        camera: Camera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 1.55,
            distance: 100.,
            fov: 1.0,
            ..Default::default()
        },
    };
    let opts = JobOptions {
        samples: 8,
        max_depth: if std::env::args().nth(2).as_deref() == Some("indirect") {
            3
        } else {
            1
        },
        linear_exr: true,
        ..Default::default()
    };
    let host = wavefront::host()?;
    let mut serial = 0u64;
    let mut frame = |name: &str, layers: &[AgingLayer]| -> Result<Vec<u8>, Box<dyn Error>> {
        let mut aging = AgingStack::default();
        for &layer in layers {
            aging.push(layer)?;
        }
        serial += 1;
        let j = host.submit_with_options(
            JobId {
                session: 2607,
                serial,
                generation: 1,
            },
            1,
            scene.clone(),
            req.clone(),
            JobOptions { aging, ..opts },
        )?;
        let status = j.wait_timeout(Duration::from_secs(30))?;
        assert_eq!(
            status.progress.phase,
            Phase::Completed,
            "{name}: {status:?}"
        );
        let result = j.frame()?.ok_or("missing frame")?;
        let exr = result.linear_exr().ok_or("missing EXR")?.to_vec();
        fs::write(out.join(format!("{name}.exr")), &exr)?;
        fs::write(out.join(format!("{name}.png")), result.png())?;
        Ok(exr)
    };
    let base = frame("base", &[])?;
    let body = Some(BodyTarget {
        body_index: 0,
        body_name: BodyName::new("Target")?,
    });
    let mut rust = AgingLayer {
        target: body,
        strength: 0.85,
        coverage: 1.,
        ..AgingLayer::preset(AgingKind::Rust)
    };
    let dust = AgingLayer {
        target: body,
        strength: 0.73,
        coverage: 1.,
        upward_bias: 0.,
        ..AgingLayer::preset(AgingKind::Dust)
    };
    assert!(
        frame(
            "disabled",
            &[AgingLayer {
                enabled: false,
                ..rust
            }]
        )? == base
    );
    assert!(
        frame(
            "strength-zero",
            &[AgingLayer {
                strength: 0.,
                ..rust
            }]
        )? == base
    );
    assert!(
        frame(
            "coverage-zero",
            &[AgingLayer {
                coverage: 0.,
                ..rust
            }]
        )? == base
    );
    for kind in AgingKind::ALL {
        let case = AgingLayer {
            target: body,
            strength: 1.,
            coverage: 1.,
            upward_bias: 0.,
            scale_mm: 8.0,
            ..AgingLayer::preset(kind)
        };
        assert!(frame(kind.key(), &[case])? != base);
    }
    let layered = frame("rust-then-dust", &[rust, dust])?;
    assert!(frame("dust-then-rust", &[dust, rust])? != layered);
    assert!(frame("repeat", &[rust, dust])? == layered);
    assert!(
        frame(
            "global",
            &[AgingLayer {
                target: None,
                ..rust
            }]
        )? != base
    );
    assert!(
        frame(
            "class-metal-refused-for-dielectric",
            &[AgingLayer {
                surface_class: solidcraft_render::job::aging::SurfaceClass::Metal,
                ..rust
            }]
        )? == base
    );
    rust.target = Some(BodyTarget {
        body_index: 0,
        body_name: BodyName::new("Old Target")?,
    });
    let mut aging = AgingStack::default();
    aging.push(rust)?;
    let err = host
        .admit(&scene, &req, JobOptions { aging, ..opts })
        .expect_err("stale target selected");
    assert_eq!(err.code, ErrorCode::InvalidRequest);
    assert!(err.message.contains("target identity changed"));
    Ok(())
}
