//! Registered tiled optical contact qualification. Optional bounded retained
//! mesh packets provide exact represented world coordinates; no CAD rewrite.
use serde_json::json;
use solidcraft_geom::{Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront::{self, CurvedContactPair, RoughBondConductor};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;

fn read_triangles(path: &Path) -> R<Vec<[Vec3; 3]>> {
    if !(44..=8 + 8192 * 36).contains(&fs::metadata(path)?.len()) {
        return Err("unbounded retained mesh".into());
    }
    let bytes = fs::read(path)?;
    if !bytes.starts_with(b"PENCERT1") || !(bytes.len() - 8).is_multiple_of(36) {
        return Err("wrong retained mesh format".into());
    }
    bytes[8..]
        .chunks_exact(36)
        .map(|row| {
            let v = |offset| {
                let at = |i| f32::from_le_bytes(row[i..i + 4].try_into().unwrap()) as f64;
                Vec3::new(at(offset), at(offset + 4), at(offset + 8))
            };
            let face = [v(0), v(12), v(24)];
            if face
                .into_iter()
                .any(|p| ![p.x, p.y, p.z].into_iter().all(f64::is_finite))
            {
                return Err("nonfinite retained geometry".into());
            }
            Ok(face)
        })
        .collect()
}
fn rounded_shell() -> Vec<[Vec3; 3]> {
    let mut triangles = Vec::new();
    let project = |x: Vec3| x.normalized().unwrap() * 21.;
    for s in [-1., 1.] {
        for t in [-1., 1.] {
            for u in [-1., 1.] {
                let [a, b, c] = [Vec3::X * s, Vec3::Y * t, Vec3::Z * u];
                let mid = |p, q| project(p + q);
                let [a, b, c, ab, bc, ca] = [
                    project(a),
                    project(b),
                    project(c),
                    mid(a, b),
                    mid(b, c),
                    mid(c, a),
                ];
                for mut row in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ca, ab, bc]] {
                    if (row[1] - row[0]).cross(row[2] - row[0]).dot(row[0]) < 0. {
                        row.swap(1, 2);
                    }
                    triangles.push(row);
                }
            }
        }
    }
    triangles
}
fn box_faces() -> Vec<[Vec3; 3]> {
    let v = [
        [-11., -8., 12.],
        [9., -8., 12.],
        [9., 12., 12.],
        [-11., 12., 12.],
        [-11., -8., 27.],
        [9., -8., 27.],
        [9., 12., 27.],
        [-11., 12., 27.],
    ]
    .map(|[x, y, z]| Vec3::new(x, y, z));
    [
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
    ]
    .map(|row| row.map(|i| v[i]))
    .to_vec()
}
fn body(name: &str, faces: Vec<[Vec3; 3]>, finish: OpaqueSurface, glass: bool) -> R<ProductMesh> {
    let mut mesh = Mesh::default();
    for row in faces {
        let n = (row[1] - row[0])
            .cross(row[2] - row[0])
            .normalized()
            .ok_or("invalid mesh face")?;
        let i = mesh.positions.len() as u32;
        mesh.positions.extend(row);
        mesh.normals.extend([n; 3]);
        mesh.triangles.push([i, i + 1, i + 2]);
        mesh.tri_face.push(0);
    }
    Ok(ProductMesh {
        name: name.into(),
        mesh: Arc::new(mesh),
        color: [143, 153, 159],
        opacity: 1.,
        surface: Some(finish),
        transmission: if glass {
            Some(Transmission::new(Vec3::new(0.012, 0.009, 0.006), None)?)
        } else {
            None
        },
        faces: Vec::new(),
    })
}
fn main() -> R<()> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let mixed = args.len() == 2 && args[1] == "--mixed-direct";
    if !(matches!(args.len(), 1 | 3 | 4) || mixed) {
        return Err(
            "usage: penumbra_tiled_curved_contact OUT_DIR [--mixed-direct | GLASS_PACKET SUPPORT_PACKET [SAVED_SETUP_RECTANGLES_ONLY]]".into(),
        );
    }
    let out = Path::new(&args[0]);
    fs::create_dir(out)?;
    let bulk = OpaqueSurface::new(Vec3::new(0.52, 0.53, 0.55), 1., 0.53, 1.5)?;
    let mut g = body(
        "Qualified glass",
        if args.len() >= 3 {
            read_triangles(Path::new(&args[1]))?
        } else {
            rounded_shell()
        },
        OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.54)?,
        true,
    )?;
    let m = body(
        "Qualified support",
        if args.len() >= 3 {
            read_triangles(Path::new(&args[2]))?
        } else {
            box_faces()
        },
        bulk,
        false,
    )?;
    let model = RoughBondConductor::from_bulk_finish(
        bulk,
        [2.7541554, 2.6111236, 2.3442123],
        [3.8322072, 3.6022472, 3.1544778],
    )?;
    let probe_model =
        RoughBondConductor::from_bulk_finish(bulk, [0.72, 1.3, 1.82], [0.8, 1.1, 1.5])?;
    let pair = CurvedContactPair {
        glass_name: g.name.clone(),
        support_name: m.name.clone(),
        conductor: model,
    };
    let capture_only = match std::env::var("PEN_CONTACT_FIXTURE_CAPTURE_ONLY").as_deref() {
        Ok("1") if args.len() >= 3 => true,
        Err(std::env::VarError::NotPresent) => false,
        _ => return Err("PEN_CONTACT_FIXTURE_CAPTURE_ONLY=1 requires retained packets".into()),
    };
    let fov = match std::env::var("PEN_CONTACT_FIXTURE_FOV") {
        Ok(value) => value.parse::<f32>()?,
        Err(std::env::VarError::NotPresent) => 0.48,
        Err(error) => return Err(error.into()),
    };
    if !(0.25..=0.75).contains(&fov) {
        return Err("PEN_CONTACT_FIXTURE_FOV must be in 0.25..=0.75 radians".into());
    }
    let bounds = g.mesh.bounds().union(&m.mesh.bounds());
    let center = (bounds.min + bounds.max) * 0.5;
    let span = bounds.max - bounds.min;
    let radius = span.dot(span).sqrt() * 0.5;
    let mut r: ImageRequest = serde_json::from_value(json!({
        "width":273,"height":167,"background":[23,28,38],"transparent_background":false,
        "camera":{"target":[center.x,center.y,center.z],"yaw":-0.63275,"pitch":0.82142,"distance":3.*radius,"fov":fov}
    }))?;
    let fixture_u32 = |key: &str, default| -> R<u32> {
        match std::env::var(key) {
            Ok(value) => value.parse().map_err(|error| format!("{key}: {error}").into()),
            Err(std::env::VarError::NotPresent) => Ok(default),
            Err(error) => Err(format!("{key}: {error}").into()),
        }
    };
    let samples = fixture_u32("PEN_CONTACT_FIXTURE_SAMPLES", 4)?;
    let seed = fixture_u32("PEN_CONTACT_FIXTURE_SEED", 1371)?;
    let timeout_seconds = fixture_u32("PEN_CONTACT_FIXTURE_TIMEOUT_SECONDS", 90)?;
    if !(1..=900).contains(&timeout_seconds) {
        return Err("PEN_CONTACT_FIXTURE_TIMEOUT_SECONDS must be in 1..=900".into());
    }
    let mut light_rig = json!({"environment":[0.8,0.85,0.96]});
    let mut original_delta = None;
    if let Some(path) = args.get(3) {
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
        let source = saved
            .pointer("/setup/job/options/lighting")
            .ok_or("saved shot has no lighting")?;
        let rectangles = source["area_lights"]
            .as_array()
            .ok_or("saved shot has no rectangular lamps")?;
        let delta = source["punctual_lights"]
            .as_array()
            .ok_or("saved shot has no delta inventory")?;
        if rectangles.is_empty() || delta.is_empty() {
            return Err("expected separate rectangular and delta sources in the saved shot".into());
        }
        // This is a true subset fixture: all rectangle values are exact
        // copies, never placed or recolored to make the test pass. Keep the
        // author's complete settings for a separate, explicit refusal check.
        light_rig = json!({"area_lights":rectangles,"environment":source["environment"]});
        original_delta = Some((source.clone(), delta.len()));
        let t = g.transmission.ok_or("fixture lost its glass")?;
        g.transmission = Some(t.with_shadow_transmission(true));
        println!(
            "SAVED_RECTANGULAR_SUBSET rectangles={} unchanged",
            rectangles.len()
        );
    }
    let opt: JobOptions = serde_json::from_value(json!({
         "samples":samples,"seed":seed,"max_depth":12,"linear_exr":true,
         "lighting":light_rig
    }))?;
    let scene = |reversed| ProductScene {
        bounds,
        meshes: if reversed {
            vec![m.clone(), g.clone()]
        } else {
            vec![g.clone(), m.clone()]
        },
    };
    let normal = wavefront::tiled_final_strict_host()?;
    let problem = normal
        .prepare_submission(scene(false), r.clone(), opt, None, CancelToken::default())
        .err()
        .ok_or("ordinary gate did not reject any overlap")?;
    assert!(
        problem.message.contains("touching or overlapping"),
        "{problem}"
    );
    let test = wavefront::tiled_final_host_with_curved_contact(pair.clone())?;
    let bad = ProductScene {
        bounds,
        meshes: vec![g.clone(), m.clone(), m.clone()],
    };
    let problem = test
        .prepare_submission(bad, r.clone(), opt, None, CancelToken::default())
        .err()
        .ok_or("ambiguous conductor admitted")?;
    assert!(problem.message.contains("ambiguous"), "{problem}");
    if let Some((lighting, count)) = original_delta {
        let mut complete = serde_json::to_value(opt)?;
        complete["lighting"] = lighting;
        let problem = test
            .prepare_submission(
                scene(false),
                r.clone(),
                serde_json::from_value(complete)?,
                None,
                CancelToken::default(),
            )
            .err()
            .ok_or("unqualified saved delta lights were admitted")?;
        assert!(
            problem.message.contains(&format!("{count} point/spot")),
            "{problem}"
        );
    } else {
        let mut shadow_scene = scene(false);
        let transmission = shadow_scene.meshes[0]
            .transmission
            .ok_or("fixture lost its glass")?;
        shadow_scene.meshes[0].transmission = Some(transmission.with_shadow_transmission(true));
        let problem = test
            .prepare_submission(shadow_scene, r.clone(), opt, None, CancelToken::default())
            .err()
            .ok_or("unsupported transparent shadows were silently altered")?;
        assert!(problem.message.contains("straight-shadow"), "{problem}");
    }
    let different = wavefront::tiled_final_host_with_curved_contact(CurvedContactPair {
        conductor: probe_model,
        ..pair
    })?;
    let render = |h: &solidcraft_render::job::ImageHost,
                  serial,
                  name: &str,
                  s,
                  r: &ImageRequest,
                  opt: JobOptions|
     -> R<Vec<u8>> {
        let ready = h.prepare_submission(s, r.clone(), opt, None, CancelToken::default())?;
        let job = h.submit_prepared(
            JobId {
                session: 15298,
                serial,
                generation: 1,
            },
            1,
            ready,
        )?;
        let status = match job.wait_timeout(Duration::from_secs(u64::from(timeout_seconds))) {
            Ok(status) => status,
            Err(error) => {
                let _ = job.cancel();
                return Err(format!("{name}: {error}").into());
            }
        };
        if status.progress.phase != Phase::Completed {
            return Err(format!("{name}: {:?}", status.error).into());
        }
        let frame = job.frame()?.ok_or("missing native frame")?;
        let exr = frame.linear_exr().ok_or("missing native EXR")?;
        fs::write(out.join(format!("{name}.png")), frame.png())?;
        fs::write(out.join(format!("{name}.exr")), exr)?;
        Ok(exr.to_vec())
    };
    if let Ok(width) = std::env::var("PEN_CONTACT_FIXTURE_WIDTH") {
        r.width = width.parse()?;
    }
    if let Ok(height) = std::env::var("PEN_CONTACT_FIXTURE_HEIGHT") {
        r.height = height.parse()?;
    }
    if mixed {
        let shift = Vec3::new(54., 0., 0.);
        let decoy = body(
            "Separated glass",
            rounded_shell()
                .into_iter()
                .map(|t| t.map(|p| p + shift))
                .collect(),
            g.surface.ok_or("missing glass finish")?,
            true,
        )?;
        let mut both = scene(false);
        both.meshes.insert(0, decoy);
        both.bounds = both
            .meshes
            .iter()
            .fold(solidcraft_geom::Aabb3::EMPTY, |b, m| {
                b.union(&m.mesh.bounds())
            });
        let mut second_pair = both.clone();
        let other_support = body(
            "Unnominated support",
            box_faces()
                .into_iter()
                .map(|t| t.map(|p| p + shift))
                .collect(),
            bulk,
            false,
        )?;
        second_pair.bounds = second_pair.bounds.union(&other_support.mesh.bounds());
        second_pair.meshes.push(other_support);

        let mut rig = serde_json::to_value(opt)?;
        rig["lighting"] = json!({
            "environment":[0,0,0],
            "area_lights":[{"center":[-36.,-18.,49.],"u":[8.,0.,0.],"v":[0.,-7.,0.],"radiance":[19.,9.,5.]}],
            "punctual_lights":[{"position_mm":[-31.,24.,47.],"color":[0.7,0.8,1.],
                 "intensity":32.,"reference_distance_mm":32.,"minimum_distance_mm":0.1}]
        });
        let both_lights: JobOptions = serde_json::from_value(rig.clone())?;
        let refusal = test
            .prepare_submission(
                second_pair,
                r.clone(),
                both_lights,
                None,
                CancelToken::default(),
            )
            .err()
            .ok_or("unnominated contact was accepted")?;
        assert!(
            refusal.message.contains("touching or overlapping"),
            "{refusal}"
        );
        let mut flagged = both.clone();
        let t = flagged.meshes[1]
            .transmission
            .ok_or("lost nominated glass")?;
        flagged.meshes[1].transmission = Some(t.with_shadow_transmission(true));
        let refusal = test
            .prepare_submission(
                flagged,
                r.clone(),
                both_lights,
                None,
                CancelToken::default(),
            )
            .err()
            .ok_or("authored glass-to-punctual shadow silently approximated")?;
        assert!(refusal.message.contains("point/spot"), "{refusal}");
        let combined = render(&test, 60, "mixed", both.clone(), &r, both_lights)?;
        let mut reversed = both.clone();
        reversed.meshes.reverse();
        assert_eq!(
            combined,
            render(&test, 61, "mixed-reversed", reversed, &r, both_lights)?
        );
        let stride = 8 + r.width as usize * 16;
        let positive = |exr: &[u8]| {
            exr[exr.len() - stride * r.height as usize..]
                .chunks_exact(stride)
                .map(|row| {
                    row[8 + r.width as usize * 4..]
                        .chunks_exact(4)
                        .filter(|v| f32::from_le_bytes((*v).try_into().unwrap()) > 0.)
                        .count()
                })
                .sum::<usize>()
        };
        for (i, key) in ["area_lights", "punctual_lights"].into_iter().enumerate() {
            let mut arm = rig.clone();
            arm["lighting"][key] = json!([]);
            let isolated = render(
                &test,
                62 + i as u64,
                &format!("mixed-without-{key}"),
                both.clone(),
                &r,
                serde_json::from_value(arm)?,
            )?;
            assert!(
                positive(&isolated) > 0,
                "source remaining without {key} lit no pixels"
            );
            assert_ne!(combined, isolated, "mixed rig did not exercise {key}");
        }
        let alternate = render(&different, 64, "mixed-index-control", both, &r, both_lights)?;
        assert_ne!(
            combined, alternate,
            "no immersed conductor response in mixed rig"
        );
        let covered = positive(&combined);
        assert!(covered > 0);
        println!(
            "MIXED_DIRECT_TILED_CONTACT positive RGB channel samples {covered}; reversed identical, second pair refused"
        );
        return Ok(());
    }
    if args.len() == 1 {
        let resilient = wavefront::tiled_final_host()?;
        let sheet = render(&resilient, 70, "resilient-sheet", scene(false), &r, opt)?;
        let reversed_sheet = render(&resilient, 71, "resilient-sheet-reversed", scene(true), &r, opt)?;
        assert_eq!(sheet, reversed_sheet, "fallback changed with body order");
        println!("RESILIENT_CONTACT_PASS strict refused, sheet exported, reverse identical");
    }
    let exact = render(&test, 1, "contact", scene(false), &r, opt)?;
    if capture_only {
        println!(
            "CURVED_CONTACT_CAPTURE {}x{} at {samples} spp, seed {seed}, {} B of EXR (no qualification controls)",
            r.width, r.height, exact.len()
        );
        return Ok(());
    }
    let reverse = render(&test, 2, "reversed", scene(true), &r, opt)?;
    let control = render(&different, 3, "index-control", scene(false), &r, opt)?;
    assert_eq!(
        exact, reverse,
        "body order changed the curved contact result"
    );
    assert_ne!(
        exact, control,
        "the camera saw no curved conductor interaction"
    );
    if args.len() == 1 {
        use solidcraft_render::job::aging::{AgingKind, AgingLayer, BodyName, BodyTarget};
        let separate = body(
            "Unrelated aged box",
            box_faces()
                .into_iter()
                .map(|t| t.map(|p| p + Vec3::new(36., 0., 0.)))
                .collect(),
            bulk,
            false,
        )?;
        let mut with_separate = scene(false);
        with_separate.bounds = with_separate.bounds.union(&separate.mesh.bounds());
        with_separate.meshes.push(separate);
        let mut layer = AgingLayer::preset(AgingKind::Patina);
        layer.strength = 1.;
        layer.coverage = 1.;
        layer.target = Some(BodyTarget {
            body_index: 2,
            body_name: BodyName::new("Unrelated aged box")?,
        });
        let mut aged = opt;
        aged.aging.push(layer)?;
        let plain = render(&test, 4, "plain-separate", with_separate.clone(), &r, opt)?;
        let aged_image = render(&test, 5, "aged-separate", with_separate.clone(), &r, aged)?;
        assert_ne!(
            plain, aged_image,
            "independent aging never affected an image pixel"
        );
        for target in [
            None,
            Some(BodyTarget {
                body_index: 1,
                body_name: BodyName::new(&m.name)?,
            }),
        ] {
            aged.aging.get_mut(0).ok_or("lost test aging")?.target = target;
            let refusal = test
                .prepare_submission(
                    with_separate.clone(),
                    r.clone(),
                    aged,
                    None,
                    CancelToken::default(),
                )
                .err()
                .ok_or("the support material changed without a contact model")?;
            assert!(refusal.message.contains("nominated pair"), "{refusal}");
        }
        println!(
            "SCOPED_AGING_PASS unrelated_target_rendered=true support_and_global_refused=true"
        );
        use solidcraft_render::{
            job::textures::{
                BaseColorMode, PlanarFrame, RuntimeTextures, TextureBinding, TextureMap,
            },
            texture_input::MapRole,
        };
        // A 4x4 opaque red RGBA PNG; no external texture dependency.
        const RED_PNG: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4,
            8, 6, 0, 0, 0, 169, 241, 158, 126, 0, 0, 0, 18, 73, 68, 65, 84, 120, 156, 99, 248, 170,
            44, 244, 31, 25, 51, 144, 46, 0, 0, 151, 56, 34, 145, 37, 191, 117, 83, 0, 0, 0, 0, 73,
            69, 78, 68, 174, 66, 96, 130,
        ];
        let red = TextureMap::new(RED_PNG.to_vec(), MapRole::BaseColor)?;
        let bind = |index, name: &str| -> R<Arc<RuntimeTextures>> {
            Ok(Arc::new(RuntimeTextures::new(vec![TextureBinding {
                body_index: index,
                body_name: name.into(),
                frame: PlanarFrame {
                    origin: [0.; 3],
                    u: [30., 0., 0.],
                    v: [0., 30., 0.],
                },
                normal_strength: 1.,
                base_color: Some(red.clone()),
                normal: None,
                roughness: None,
                metallic: None,
                base_color_mode: BaseColorMode::Replace,
                flip_v: false,
            }])?))
        };
        let mut mapped = r.clone();
        mapped.textures = Some(bind(2, "Unrelated aged box")?);
        let textured = render(
            &test,
            6,
            "mapped-separate",
            with_separate.clone(),
            &mapped,
            opt,
        )?;
        assert_ne!(
            plain, textured,
            "the unrelated map never affected an image pixel"
        );
        mapped.textures = Some(bind(1, &m.name)?);
        let refusal = test
            .prepare_submission(with_separate, mapped, opt, None, CancelToken::default())
            .err()
            .ok_or("mapped support was admitted without a contact material")?;
        assert!(refusal.message.contains("nominated pair"), "{refusal}");
        println!("SCOPED_MAPS_PASS unrelated_target_rendered=true support_refused=true");
    }
    println!(
        "TILED_CURVED_CONTACT_PASS {}x{} at {samples} spp, seed {seed}, {} B of EXR",
        r.width,
        r.height,
        exact.len()
    );
    Ok(())
}
