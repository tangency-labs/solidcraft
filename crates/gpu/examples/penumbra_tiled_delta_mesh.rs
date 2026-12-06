//! Bounded point/spot witnesses in the registered tiled engine.
use serde_json::json;
use solidcraft_geom::{Aabb3, Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront::{self, CurvedContactPair, RoughBondConductor};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
const W: usize = 264;
const H: usize = 24;

fn subdivide([a, b, c]: [Vec3; 3]) -> [[Vec3; 3]; 4] {
    let (u, v, w) = ((a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5);
    [[a, u, w], [u, b, v], [w, v, c], [w, u, v]]
}
fn slab(mesh: bool) -> Vec<[Vec3; 3]> {
    let v = [
        [-18., -18., -3.],
        [18., -18., -3.],
        [18., 18., -3.],
        [-18., 18., -3.],
        [-18., -18., 3.],
        [18., -18., 3.],
        [18., 18., 3.],
        [-18., 18., 3.],
    ]
    .map(|[a, b, c]| Vec3::new(a, b, c));
    let faces = [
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
    .map(|r| r.map(|i| v[i]));
    if mesh {
        faces.into_iter().flat_map(subdivide).collect()
    } else {
        faces.to_vec()
    }
}
fn round() -> Vec<[Vec3; 3]> {
    let project = |p: Vec3| p.normalized().unwrap() * 14.;
    let mut faces = Vec::new();
    for x in [-1., 1.] {
        for y in [-1., 1.] {
            for z in [-1., 1.] {
                let c = [Vec3::X * x, Vec3::Y * y, Vec3::Z * z];
                for mut t in subdivide(c).map(|row| row.map(project)) {
                    if (t[1] - t[0]).cross(t[2] - t[0]).dot(t[0]) < 0. {
                        t.swap(1, 2);
                    }
                    faces.push(t);
                }
            }
        }
    }
    faces
}
fn plane(z: f64, half: f64) -> [[Vec3; 3]; 2] {
    let [a, b, c, d] = [[-half, -half], [half, -half], [half, half], [-half, half]]
        .map(|[x, y]| Vec3::new(x, y, z));
    [[a, b, c], [a, c, d]]
}
fn body(name: &str, faces: impl IntoIterator<Item = [Vec3; 3]>, color: [u8; 3]) -> ProductMesh {
    let mut mesh = Mesh::default();
    for t in faces {
        let n = (t[1] - t[0]).cross(t[2] - t[0]).normalized().unwrap();
        let k = mesh.positions.len() as u32;
        mesh.positions.extend(t);
        mesh.normals.extend([n; 3]);
        mesh.triangles.push([k, k + 1, k + 2]);
        mesh.tri_face.push(0);
    }
    ProductMesh {
        name: name.into(),
        mesh: Arc::new(mesh),
        color,
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: vec![],
    }
}
fn scene(kind: u32, blocker: Option<f64>, reverse: bool) -> R<ProductScene> {
    let mut glass = body(
        "Optical object",
        if kind == 2 { round() } else { slab(kind == 1) },
        [0; 3],
    );
    glass.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?);
    glass.transmission = Some(
        Transmission::new(Vec3::new(0.012, 0.023, 0.034), None)?.with_shadow_transmission(true),
    );
    let mut meshes = vec![glass, body("Measured receiver", plane(-22., 9.), [200; 3])];
    if reverse {
        meshes.reverse();
    }
    if let Some(z) = blocker {
        meshes.push(body("Opaque screen", plane(z, 17.), [0; 3]));
    }
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { bounds, meshes })
}
fn options(spot: Option<[f64; 3]>) -> R<JobOptions> {
    let mut light = json!({"position_mm":[2.0,1.1,28.0],"color":[1.0,0.8,0.6],
        "intensity":54.0,"reference_distance_mm":4.0,"minimum_distance_mm":0.1});
    if let Some(axis) = spot {
        light["cone"] = json!({"emitted_axis":axis,"inner_half_angle_radians":0.1,"outer_half_angle_radians":0.4});
    }
    Ok(serde_json::from_value(
        json!({"seed":473,"samples":2,"max_depth":6,"linear_exr":true,
         "lighting":{"environment":[0,0,0],"punctual_lights":[light]}}),
    )?)
}
fn submit(
    h: &ImageHost,
    out: &Path,
    label: &str,
    i: u64,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> R<Vec<u8>> {
    let prepared = h.prepare_submission(s, r.clone(), o, None, CancelToken::default())?;
    let j = h.submit_prepared(
        JobId {
            session: 29067,
            serial: i,
            generation: 1,
        },
        1,
        prepared,
    )?;
    let st = j.wait_timeout(Duration::from_secs(90))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{label}: {:?}", st.error).into());
    }
    let frame = j.frame()?.ok_or("missing native witness frame")?;
    let exr = frame.linear_exr().ok_or("missing native witness EXR")?;
    fs::write(out.join(format!("{label}.exr")), exr)?;
    fs::write(out.join(format!("{label}.png")), frame.png())?;
    Ok(exr.to_vec())
}
fn inspect(exr: &[u8]) -> ([f64; 3], usize) {
    inspect_size(exr, W, H)
}
fn inspect_size(exr: &[u8], width: usize, height: usize) -> ([f64; 3], usize) {
    // All files in the witness are uncompressed A/B/G/R scanlines.
    let stride = 8 + width * 16;
    let mut sum = [0.; 3];
    let mut positives = 0;
    for (y, row) in exr[exr.len() - height * stride..]
        .chunks_exact(stride)
        .enumerate()
    {
        let word = |i| u32::from_le_bytes(row[i..i + 4].try_into().unwrap());
        assert_eq!((word(0) as usize, word(4) as usize), (y, width * 16));
        for x in 0..width {
            assert_eq!(f32::from_bits(word(8 + x * 4)), 1.);
            for (c, total) in sum.iter_mut().enumerate() {
                let v = f32::from_bits(word(8 + ((3 - c) * width + x) * 4));
                assert!(v.is_finite() && v >= 0.);
                *total += f64::from(v);
                if c == 0 && v > 0. {
                    positives += 1;
                }
            }
        }
    }
    (sum.map(|n| n / (width * height) as f64), positives)
}

// A subdivision of the same four-millimetre receiver, not four extra
// overlapping surfaces. Powers of two keep the partition exactly tiled.
fn receiver_partition_count(probe: &serde_json::Value) -> R<u32> {
    let legacy = probe.get("split_receivers");
    if probe.get("receiver_partitions").is_some() && legacy.is_some() {
        return Err("specify receiver_partitions or split_receivers, not both".into());
    }
    match probe.get("receiver_partitions") {
        Some(value) => match value.as_u64() {
            Some(1) => Ok(1),
            Some(2) => Ok(2),
            Some(4) => Ok(4),
            _ => Err("receiver_partitions must be 1, 2 or 4".into()),
        },
        None => match legacy {
            None => Ok(1),
            Some(value) => match value.as_bool() {
                Some(true) => Ok(2),
                Some(false) => Ok(1),
                None => Err("split_receivers must be a boolean".into()),
            },
        },
    }
}

#[cfg(test)]
#[test]
fn retained_receiver_partition_contract() {
    for (settings, count) in [
        (json!({}), 1),
        (json!({"split_receivers":false}), 1),
        (json!({"split_receivers":true}), 2),
        (json!({"receiver_partitions":4}), 4),
    ] {
        assert_eq!(receiver_partition_count(&settings).unwrap(), count);
    }
    for settings in [
        json!({"receiver_partitions":3}),
        json!({"receiver_partitions":"4"}),
        json!({"receiver_partitions":2,"split_receivers":true}),
        json!({"split_receivers":2}),
    ] {
        assert!(receiver_partition_count(&settings).is_err());
    }
}

fn retained_faces(path: &Path) -> R<Vec<[Vec3; 3]>> {
    if !(44..=8 + 8192 * 36).contains(&fs::metadata(path)?.len()) {
        return Err("unbounded retained mesh".into());
    }
    let raw = fs::read(path)?;
    if !raw.starts_with(b"PENCERT1") || !(raw.len() - 8).is_multiple_of(36) {
        return Err("invalid retained mesh packet".into());
    }
    raw[8..]
        .chunks_exact(36)
        .map(|row| {
            let p = |i: usize| {
                let at = |j| f32::from_le_bytes(row[j..j + 4].try_into().unwrap()) as f64;
                Vec3::new(at(i), at(i + 4), at(i + 8))
            };
            let face = [p(0), p(12), p(24)];
            if face
                .iter()
                .any(|v| ![v.x, v.y, v.z].into_iter().all(f64::is_finite))
            {
                return Err("nonfinite retained geometry".into());
            }
            Ok(face)
        })
        .collect()
}

fn run_retained(out: &Path, args: &[std::ffi::OsString]) -> R<()> {
    let config = std::path::Path::new(&args[3]);
    if fs::metadata(config)?.len() > 4096 {
        return Err("unbounded retained point witness".into());
    }
    let probe: serde_json::Value = serde_json::from_slice(&fs::read(config)?)?;
    let receiver: [f64; 3] = serde_json::from_value(probe["receiver"].clone())?;
    if !receiver.into_iter().all(f64::is_finite) {
        return Err("nonfinite receiver".into());
    }
    let center = Vec3::new(receiver[0], receiver[1], receiver[2]);
    let gfaces = retained_faces(Path::new(&args[1]))?;
    let mfaces = retained_faces(Path::new(&args[2]))?;
    let mut glass = body("Retained closed glass", gfaces, [0; 3]);
    glass.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.54)?);
    glass.transmission = Some(
        Transmission::new(Vec3::new(0.012, 0.009, 0.006), None)?.with_shadow_transmission(true),
    );
    let mut metal = body("Retained metal support", mfaces, [158, 160, 169]);
    let finish = OpaqueSurface::new(Vec3::new(0.52, 0.53, 0.55), 1., 0.53, 1.5)?;
    metal.surface = Some(finish);
    let partitions = receiver_partition_count(&probe)?;
    let matte = |name: &str, scale, shift| {
        body(
            name,
            plane(0., 2.).map(|row| row.map(|p| Vec3::new(p.x * scale + shift, p.y, p.z) + center)),
            [210; 3],
        )
    };
    let reference = [
        [471.0, 2.32, 3.10],
        [496.0, 2.36, 3.19],
        [582.0, 2.60, 3.58],
        [617.0, 2.67, 3.72],
        [659.0, 2.76, 3.84],
    ];
    // Reference surface only, not a claim that the CAD support is titanium.
    let provided = probe
        .get("conductor_spectrum_nm")
        .map(|v| serde_json::from_value::<Vec<[f64; 3]>>(v.clone()))
        .transpose()?;
    let pair = CurvedContactPair {
        glass_name: glass.name.clone(),
        support_name: metal.name.clone(),
        conductor: RoughBondConductor::from_sampled_bulk_finish(
            finish,
            provided.as_deref().unwrap_or(&reference),
        )?,
    };
    let mut meshes = vec![glass, metal];
    let receiver_names: Vec<_> = (0..partitions)
        .map(|index| {
            let name = format!("Retained receiver {}", index + 1);
            let scale = 1.0 / f64::from(partitions);
            let shift = 2.0 * (2.0 * f64::from(index) + 1.0 - f64::from(partitions)) * scale;
            meshes.push(matte(&name, scale, shift));
            name
        })
        .collect();
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    let s = ProductScene { bounds, meshes };
    let dimension = |name, default, limit| -> R<usize> {
        match probe.get(name) {
            None => Ok(default),
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=limit).contains(n))
                .map(|n| n as usize)
                .ok_or_else(|| format!("{name} exceeds retained fixture bounds").into()),
        }
    };
    let width = dimension("width", W, 512)?;
    let height = dimension("height", H, 64)?;
    let samples = dimension("samples", 1, 64)?;
    let r: ImageRequest = serde_json::from_value(json!({
        "width":width,"height":height,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":receiver,"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,
                  "distance":2.5,"fov":0.007}
    }))?;
    let mut lamps = vec![probe["light"].clone()];
    if let Some(extra) = probe.get("extra_punctual_lights") {
        lamps.extend(
            extra
                .as_array()
                .ok_or("extra_punctual_lights must be an array")?
                .iter()
                .cloned(),
        );
    }
    let panels = match probe.get("area_lights") {
        None => Vec::new(),
        Some(v) => v.as_array().ok_or("area_lights must be an array")?.clone(),
    };
    let o: JobOptions = serde_json::from_value(
        json!({"seed":473,"samples":samples,"max_depth":6,"linear_exr":true,
         "lighting":{"environment":probe.get("environment").cloned().unwrap_or(json!([0,0,0])),
                    "punctual_lights":lamps,"area_lights":panels}}),
    )?;
    if args.get(4).is_some_and(|v| v == "--admission-only") {
        let normal = wavefront::tiled_final_strict_host()?;
        let refusal = normal
            .prepare_submission(s, r, o, None, CancelToken::default())
            .err()
            .ok_or("normal profile admitted an uncertified contact")?;
        assert!(
            refusal
                .message
                .contains("transverse crossing in packed traversal geometry"),
            "geometric evidence was not reported: {}",
            refusal.message
        );
        assert!(refusal.message.contains("no qualified optical interface"));
        println!(
            "RETAINED_NATIVE_CONTACT_ADMISSION_REFUSED {}",
            refusal.message
        );
        return Ok(());
    }
    let scout = probe["scout"]
        .as_array()
        .map(|_| serde_json::from_value::<[f64; 3]>(probe["scout"].clone()))
        .transpose()?
        .map(|[x, y, z]| Vec3::new(x, y, z));
    let host_builder = match probe.get("distinct_facet_pairs").and_then(|v| v.as_bool()) {
        Some(true) => wavefront::tiled_delta_mesh_distinct_host,
        _ if probe.get("distinct_facet_pairs").is_none_or(|v| v.is_boolean()) =>
            wavefront::tiled_delta_mesh_receivers_host,
        _ => return Err("distinct_facet_pairs must be a boolean".into()),
    };
    let host = host_builder(
        receiver_names.clone(),
        Some(pair.clone()),
        scout,
    )?;
    let reverse_host = host_builder(
        receiver_names.into_iter().rev().collect(),
        Some(pair),
        scout,
    )?;
    let master = submit(&host, out, "retained-authored-point", 1, s.clone(), &r, o)?;
    let (rgb, visible) = inspect_size(&master, width, height);
    println!(
        "RETAINED_NATIVE_DELTA visible_pixels={visible}/{} mean_rgb={rgb:?}",
        width * height
    );
    if visible == 0 || rgb[0] <= 0. {
        return Err("no retained, native refracted path found in the bounded witness".into());
    }
    let mut reversed = s;
    reversed.meshes.reverse();
    let reverse = submit(
        &reverse_host,
        out,
        "retained-authored-point-reversed",
        2,
        reversed,
        &r,
        o,
    )?;
    assert_eq!(
        master, reverse,
        "retained delta receipt depends on body packing order"
    );
    Ok(())
}

// A closed shell with two tilted prongs and an optional central prong. The bridge is
// outside the receiver/light paths but keeps one connected manifold.
fn spotlight_wedges(receiver: Vec3, emitter: Vec3, ior: f64, reverse: bool, third: bool) -> R<ProductScene> {
    let xs: &[f64] = if third {
        &[-1.39, -0.61, -0.39, 0.39, 0.61, 1.39]
    } else {
        &[-1.39, -0.61, 0.61, 1.39]
    };
    let ys = [-0.43, 0.51, 1.5];
    let z = |x: f64, top: bool| {
        let center_x = if x.abs() < 0.5 { 0. } else { x.signum() };
        let first = Vec3::new(center_x, receiver.y, -2.);
        let last = Vec3::new(center_x, receiver.y, 2.);
        let incoming = (first - receiver).normalized().unwrap();
        let outgoing = (emitter - last).normalized().unwrap();
        let (center, normal) = if top {
            (last, Vec3::Z * ior - outgoing)
        } else {
            (first, incoming - Vec3::Z * ior)
        };
        center.z - normal.x / normal.z * (x - center_x)
    };
    let vertex = |(x, y): (usize, usize), top| Vec3::new(xs[x], ys[y], z(xs[x], top));
    let columns = xs.len() - 1;
    let used = |x: usize, y: usize| y == 1 || x % 2 == 0;
    let mut faces = Vec::new();
    let mut quad = |[a, b, c, d]: [Vec3; 4]| faces.extend([[a, b, c], [a, c, d]]);
    for y in 0..2 {
        for x in 0..columns {
            if !used(x, y) {
                continue;
            }
            let corners = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
            let [a, b, c, d] = corners.map(|p| vertex(p, false));
            quad([a, d, c, b]);
            quad(corners.map(|p| vertex(p, true)));
            let neighbors = [
                y > 0 && used(x, y - 1),
                x + 1 < columns && used(x + 1, y),
                y < 1 && used(x, y + 1),
                x > 0 && used(x - 1, y),
            ];
            for (i, attached) in neighbors.into_iter().enumerate() {
                if !attached {
                    let p = corners[i];
                    let q = corners[(i + 1) % 4];
                    quad([
                        vertex(p, false),
                        vertex(q, false),
                        vertex(q, true),
                        vertex(p, true),
                    ]);
                }
            }
        }
    }
    let mut glass = body("Bridged optical wedges", faces, [0; 3]);
    glass.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    glass.transmission = Some(
        Transmission::new(Vec3::new(0.012, 0.012, 0.012), None)?.with_shadow_transmission(true),
    );
    let matte = body(
        "Measured receiver",
        plane(0., 0.25).map(|row| row.map(|p| p + receiver)),
        [210; 3],
    );
    let mut meshes = vec![glass, matte];
    if reverse {
        meshes.reverse();
    }
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { bounds, meshes })
}

fn run_spotlight_roots(out: &Path, distinct: bool) -> R<()> {
    let receiver = Vec3::new(0., 0.17, -7.);
    let emitter = Vec3::new(0., 0.17, 8.);
    let ior = 1.54;
    let (width, height) = (48, 12);
    let req: ImageRequest = serde_json::from_value(json!({
        "width":width,"height":height,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":[receiver.x,receiver.y,receiver.z],"yaw":0.0,
                  "pitch":std::f64::consts::FRAC_PI_2,"distance":2.5,"fov":0.002}
    }))?;
    let mut results = Vec::new();
    let mut isolated = Vec::new();
    for (index, side) in [-1., 1.].into_iter().enumerate() {
        let into_spot = (Vec3::new(side, 0.17, 2.) - emitter).normalized().unwrap();
        let options: JobOptions = serde_json::from_value(json!({
            "seed":473,"samples":1,"max_depth":3,"linear_exr":true,
            "lighting":{"environment":[0,0,0],"punctual_lights":[{
                "position_mm":[emitter.x,emitter.y,emitter.z],"color":[1.0,1.0,1.0],
                "intensity":48.0,"reference_distance_mm":4.0,"minimum_distance_mm":0.1,
                "cone":{"emitted_axis":[into_spot.x,into_spot.y,into_spot.z],
                        "inner_half_angle_radians":0.06,"outer_half_angle_radians":0.2}
            }]}
        }))?;
        // Seed the *other* wedge, a valid geometric path with zero spot
        // weight. The unseeded broad search must find the lit wedge.
        let host = wavefront::tiled_delta_mesh_witness_host(
            "Measured receiver".into(),
            None,
            Some(Vec3::new(-side, 0.17, 2.)),
        )?;
        let label = if side < 0. { "spot-left" } else { "spot-right" };
        let exr = submit(
            &host,
            out,
            label,
            2 * index as u64 + 1,
            spotlight_wedges(receiver, emitter, ior, false, false)?,
            &req,
            options,
        )?;
        let reversed = submit(
            &host,
            out,
            &format!("{label}-reversed"),
            2 * index as u64 + 2,
            spotlight_wedges(receiver, emitter, ior, true, false)?,
            &req,
            options,
        )?;
        assert_eq!(exr, reversed, "spot result depends on body packing order");
        let (mean, positives) = inspect_size(&exr, width, height);
        println!(
            "SPOT_TWO_ROOTS {label} lit_pixels={positives}/{} mean={mean:?}",
            width * height
        );
        results.push((positives, mean));
        isolated.push(exr);
    }
    for (positive, mean) in results {
        assert_eq!(
            positive,
            width * height,
            "an out-of-cone geometric branch suppressed an illuminated branch"
        );
        assert!(mean[0] > 0.01, "illuminated branch has insufficient energy");
    }
    if distinct {
        let options: JobOptions = serde_json::from_value(json!({
            "seed":473,"samples":1,"max_depth":3,"linear_exr":true,
            "lighting":{"environment":[0,0,0],"punctual_lights":[{
                "position_mm":[emitter.x,emitter.y,emitter.z],"color":[1.0,1.0,1.0],
                "intensity":48.0,"reference_distance_mm":4.0,"minimum_distance_mm":0.1
            }]}
        }))?;
        let mut combined = Vec::new();
        // Both repeated fast/cache seeds and a reversed preferred seed must
        // produce the same two-path sum, without counting duplicate pairs.
        for (i, side) in [-1., 1.].into_iter().enumerate() {
            let host = wavefront::tiled_delta_mesh_distinct_host(
                vec!["Measured receiver".into()],
                None,
                Some(Vec3::new(side, 0.17, 2.)),
            )?;
            combined.push(submit(
                &host, out, &format!("point-distinct-{i}"), 10 + i as u64,
                spotlight_wedges(receiver, emitter, ior, i == 1, false)?, &req, options,
            )?);
        }
        assert_eq!(combined[0], combined[1], "seed/order changed the known two-root sum");
        let stride = 8 + 16 * width;
        let pixels = |index: usize, bytes: &[u8]| {
            let start = bytes.len() - height * stride + (index / width) * stride + 8;
            let col = index % width;
            [3, 2, 1].map(|channel| {
                let offset = start + (channel * width + col) * 4;
                f32::from_le_bytes(bytes[offset..offset+4].try_into().unwrap())
            })
        };
        let mut max_error = 0.0f32;
        for i in 0..width*height {
            let [both, left, right] = [&combined[0], &isolated[0], &isolated[1]].map(|exr| pixels(i, exr));
            for c in 0..3 {
                let error = (both[c] - (left[c]+right[c])).abs();
                assert!(error <= 5e-6 * (left[c] + right[c]).max(1.0), "pixel {i} channel {c}: {both:?} != sum of {left:?} and {right:?}");
                max_error = max_error.max(error);
            }
        }
        println!("DISTINCT_TWO_ROOTS compared={} max_linear_error={max_error:e}", 3*width*height);
        let overflow = wavefront::tiled_delta_mesh_distinct_host(vec!["Measured receiver".into()], None, None)?;
        let error = submit(&overflow, out, "point-three-roots", 12,
            spotlight_wedges(receiver, emitter, ior, false, true)?, &req, options)
            .expect_err("known-truncated third path exported");
        assert!(error.to_string().contains("exceeded two contributing facet pairs"), "{error}");
        assert!(!out.join("point-three-roots.exr").exists());
        println!("DISTINCT_THREE_ROOTS_REFUSED without partial EXR");
    }
    Ok(())
}

fn run_punctual_rig(out: &Path) -> R<()> {
    let (width, height) = (48, 12);
    let req: ImageRequest = serde_json::from_value(json!({
        "width":width,"height":height,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":[3.1,2.1,-22.0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,
                  "distance":2.5,"fov":0.015}
    }))?;
    let receiver = [3.1, 2.1, -22.];
    let light = |p: [f64; 3], l: [f64; 3], spot: bool| {
        let mut v = json!({"position_mm":p,"color":l,"intensity":54.0,
                            "reference_distance_mm":4.0,"minimum_distance_mm":0.1});
        if spot {
            let axis = Vec3::new(receiver[0] - p[0], receiver[1] - p[1], receiver[2] - p[2])
                .normalized()
                .unwrap();
            v["cone"] = json!({"emitted_axis":[axis.x,axis.y,axis.z],
                              "inner_half_angle_radians":0.1,"outer_half_angle_radians":0.4});
        }
        v
    };
    let point = light([2., 1.1, 28.], [1., 0.2, 0.1], false);
    let spot = light([5., -1., 26.], [0.1, 0.3, 1.], true);
    let dark = light([2., 1.1, 28.], [0., 0., 0.], false);
    let variants = [
        ("point", vec![point.clone()]),
        ("spot", vec![spot.clone()]),
        ("mixed", vec![dark.clone(), point.clone(), spot.clone()]),
        ("reversed", vec![spot, point, dark]),
    ];
    let mut frames = Vec::new();
    let host = wavefront::tiled_delta_mesh_witness_host("Measured receiver".into(), None, None)?;
    for (i, (label, lamps)) in variants.into_iter().enumerate() {
        let o: JobOptions = serde_json::from_value(json!({
            "seed":473,"samples":1,"max_depth":4,"linear_exr":true,
            "lighting":{"environment":[0,0,0],"punctual_lights":lamps}
        }))?;
        frames.push(submit(
            &host,
            out,
            label,
            100 + i as u64,
            scene(1, None, i == 3)?,
            &req,
            o,
        )?);
    }
    for f in &frames[..2] {
        let (mean, covered) = inspect_size(f, width, height);
        assert!(mean.iter().all(|v| *v > 0.0) && covered == width * height);
    }
    let stride = 8 + width * 16;
    let data = frames
        .iter()
        .map(|f| f[f.len() - height * stride..].chunks_exact(stride))
        .collect::<Vec<_>>();
    let mut max_error = 0.0_f32;
    for (((a, b), c), d) in data[0]
        .clone()
        .zip(data[1].clone())
        .zip(data[2].clone())
        .zip(data[3].clone())
    {
        for j in width..4 * width {
            let value =
                |row: &[u8]| f32::from_le_bytes(row[8 + j * 4..12 + j * 4].try_into().unwrap());
            max_error = max_error.max((value(c) - (value(a) + value(b))).abs());
            max_error = max_error.max((value(c) - value(d)).abs());
        }
    }
    assert!(
        max_error < 2e-6,
        "mixed rig disagrees with separate sources: {max_error}"
    );
    println!(
        "PUNCTUAL_RIG passed {} receiver pixels: point + spot + dark and reversed order, max residual {max_error}",
        width * height
    );
    Ok(())
}

fn run_mixed_finite_rig(out: &Path) -> R<()> {
    let (width, height) = (24, 8);
    let req: ImageRequest = serde_json::from_value(json!({
        "width":width,"height":height,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":[3.1,2.1,-22.0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,
                  "distance":2.5,"fov":0.015}
    }))?;
    let host = wavefront::tiled_delta_mesh_witness_host("Measured receiver".into(), None, None)?;
    let variants = [
        ("points-only", true, false),
        ("panels-only", false, true),
        ("mixed", true, true),
    ];
    let mut frames = Vec::new();
    for (i, (label, points, panels)) in variants.into_iter().enumerate() {
        let color = |c: [f64; 3], live| if live { c } else { [0.; 3] };
        // Preserve source slots and camera random streams in all three
        // controls. Every straight path to these lights crosses the slab:
        // the panel-only output cannot come from an ordinary direct shadow.
        let o: JobOptions = serde_json::from_value(json!({
            "seed":473,"samples":24,"max_depth":6,"linear_exr":true,
            "lighting":{"environment":[0,0,0],
            "area_lights":[{
                "center":[0,0,26],"u":[12,0,0],"v":[0,-12,0],
                "radiance":color([0.3,1.3,0.8],panels)
            }],
            "punctual_lights":[{
                "position_mm":[2.0,1.1,28.0],"color":color([1.0,0.2,0.1],points),
                "intensity":54.0,"reference_distance_mm":4.0,"minimum_distance_mm":0.1
            },{
                "position_mm":[5.0,-1.0,26.0],"color":color([0.1,0.3,1.0],points),
                "intensity":54.0,"reference_distance_mm":4.0,"minimum_distance_mm":0.1,
                "cone":{"emitted_axis":[-0.04,0.06,-1.0],
                        "inner_half_angle_radians":0.1,"outer_half_angle_radians":0.4}
            }]}
        }))?;
        frames.push(submit(
            &host,
            out,
            label,
            250 + i as u64,
            scene(1, None, false)?,
            &req,
            o,
        )?);
    }
    let stride = 8 + width * 16;
    let data = frames
        .iter()
        .map(|f| f[f.len() - height * stride..].chunks_exact(stride))
        .collect::<Vec<_>>();
    let mut max_error = 0.0_f32;
    for ((a, b), c) in data[0].clone().zip(data[1].clone()).zip(data[2].clone()) {
        for j in width..4 * width {
            let value =
                |row: &[u8]| f32::from_le_bytes(row[8 + j * 4..12 + j * 4].try_into().unwrap());
            max_error = max_error.max((value(c) - (value(a) + value(b))).abs());
        }
    }
    let (p, pc) = inspect_size(&frames[0], width, height);
    let (a, ac) = inspect_size(&frames[1], width, height);
    assert_eq!(pc, width * height);
    assert!(
        ac > 0 && a[1] > 0.001 && p[0] > 0.001,
        "both partitions must be visible"
    );
    assert!(
        max_error < 2e-6,
        "mixed rig disagrees with source partitions: {max_error}"
    );
    println!(
        "MIXED_FINITE_RIG covered {pc} punctual and {ac} panel receiver pixels; max linear residual {max_error}, punctual {p:?}, panel {a:?}"
    );
    Ok(())
}

fn run_multiple_receivers(out: &Path) -> R<()> {
    let (width, height) = (40, 20);
    let req: ImageRequest = serde_json::from_value(json!({
        "width":width,"height":height,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":[0.0,0.0,-22.0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,
                  "distance":5.0,"fov":0.6}
    }))?;
    let o: JobOptions = serde_json::from_value(json!({
        "seed":473,"samples":1,"max_depth":6,"linear_exr":true,
        "lighting":{"environment":[0,0,0],"punctual_lights":[{
            "position_mm":[2.0,1.1,28.0],"color":[1.0,1.0,1.0],
            "intensity":54.0,"reference_distance_mm":4.0,"minimum_distance_mm":0.1
        }]}
    }))?;
    let mut scene = scene(1, None, false)?;
    // Red plane and independently tessellated, tilted green plane.
    let red = body(
        "red receiver",
        plane(0., 0.9).map(|t| t.map(|p| p + Vec3::new(-1.5, 0., -22.))),
        [255, 0, 0],
    );
    let green = body(
        "green receiver",
        plane(0., 0.9)
            .into_iter()
            .flat_map(subdivide)
            .map(|t| t.map(|p| Vec3::new(p.x + 1.5, p.y, -22.0 + 0.25 * p.x))),
        [0, 255, 0],
    );
    scene.meshes.truncate(1);
    scene.meshes.extend([red, green]);
    scene.bounds = scene
        .meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    let modes = [
        ("red", vec!["red receiver"]),
        ("green", vec!["green receiver"]),
        ("both", vec!["red receiver", "green receiver"]),
        ("reversed", vec!["green receiver", "red receiver"]),
    ];
    let mut frames = Vec::new();
    for (i, (label, names)) in modes.into_iter().enumerate() {
        let host = wavefront::tiled_delta_mesh_receivers_host(
            names.into_iter().map(str::to_owned).collect(),
            None,
            None,
        )?;
        let mut captured = scene.clone();
        if i == 3 {
            captured.meshes.reverse();
        }
        frames.push(submit(
            &host,
            out,
            label,
            450 + i as u64,
            captured,
            &req,
            o,
        )?);
    }
    let stride = 8 + width * 16;
    let data = frames
        .iter()
        .map(|f| f[f.len() - height * stride..].chunks_exact(stride))
        .collect::<Vec<_>>();
    let mut red_count = 0;
    let mut green_count = 0;
    let mut error = 0.0_f32;
    for (((a, b), c), d) in data[0]
        .clone()
        .zip(data[1].clone())
        .zip(data[2].clone())
        .zip(data[3].clone())
    {
        for j in width..4 * width {
            let at =
                |row: &[u8]| f32::from_le_bytes(row[8 + j * 4..12 + j * 4].try_into().unwrap());
            error = error
                .max((at(c) - at(a) - at(b)).abs())
                .max((at(c) - at(d)).abs());
            if j >= 3 * width && at(a) > 0.0 {
                red_count += 1;
            }
            if j >= 2 * width && j < 3 * width && at(b) > 0.0 {
                green_count += 1;
            }
        }
    }
    assert!(
        red_count > 20 && green_count > 20 && error < 2e-6,
        "wrong packed receiver ownership: red {red_count}, green {green_count}, max residual {error}"
    );
    println!(
        "MULTIPLE_RECEIVERS red {red_count}, tilted green {green_count}, max linear residual {error}"
    );
    let duplicate = wavefront::tiled_delta_mesh_receivers_host(
        vec!["red receiver".into(), "red receiver".into()],
        None,
        None,
    )?;
    let bad = duplicate.prepare_submission(scene, req, o, None, CancelToken::default());
    assert!(matches!(bad,Err(e) if e.message.contains("unique bounded matte")));
    Ok(())
}

fn run_multiple_shells(out: &Path) -> R<()> {
    let (width, height) = (16, 8);
    let req: ImageRequest = serde_json::from_value(json!({
        "width":width,"height":height,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":[0.0,0.0,-22.0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,
                  "distance":5.0,"fov":1.1}
    }))?;
    let mut o = options(None)?;
    o.samples = 1;
    let mut meshes = Vec::new();
    for (name, x, sigma) in [("west", -11., 0.012), ("east", 11., 0.033)] {
        let mut mesh = body(
            name,
            slab(true)
                .into_iter()
                .map(|t| t.map(|p| Vec3::new(p.x * 0.58 + x, p.y * 0.65, p.z))),
            [0; 3],
        );
        mesh.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?);
        mesh.transmission = Some(
            Transmission::new(Vec3::new(sigma, 0.023, 0.034), None)?.with_shadow_transmission(true),
        );
        meshes.push(mesh);
    }
    meshes.push(body("receiver", plane(-22., 14.), [200; 3]));
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    let scene = ProductScene { bounds, meshes };
    let modes = [
        ("west", vec!["west"]),
        ("east", vec!["east"]),
        ("both", vec!["west", "east"]),
        ("reversed", vec!["east", "west"]),
    ];
    let witness = |names: Vec<&str>| {
        wavefront::tiled_delta_mesh_shells_host(
            vec!["receiver".into()],
            names.into_iter().map(str::to_owned).collect(),
        )
    };
    let mut frames = Vec::new();
    for (i, (label, names)) in modes.into_iter().enumerate() {
        let mut captured = scene.clone();
        if i == 3 {
            captured.meshes.reverse();
        }
        let host = witness(names)?;
        frames.push(submit(
            &host,
            out,
            label,
            470 + i as u64,
            captured,
            &req,
            o,
        )?);
    }
    for (i, names) in [
        vec!["west", "west"],
        vec!["west", "missing"],
        vec!["receiver"],
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            witness(names)?
                .prepare_submission(scene.clone(), req.clone(), o, None, CancelToken::default())
                .is_err(),
            "invalid nomination {} was accepted",
            i
        );
    }
    let stride = 8 + width * 16;
    let data: Vec<_> = frames
        .iter()
        .map(|f| f[f.len() - height * stride..].chunks_exact(stride))
        .collect();
    let mut positive = [0; 2];
    let mut residual = 0.0_f32;
    for (((a, b), c), d) in data[0]
        .clone()
        .zip(data[1].clone())
        .zip(data[2].clone())
        .zip(data[3].clone())
    {
        for j in width..4 * width {
            let at = |r: &[u8]| f32::from_le_bytes(r[8 + 4 * j..12 + 4 * j].try_into().unwrap());
            assert!(
                [at(a), at(b), at(c), at(d)]
                    .iter()
                    .all(|v| v.is_finite() && *v >= 0.0)
            );
            if j >= 3 * width {
                positive[0] += usize::from(at(a) > 0.0);
                positive[1] += usize::from(at(b) > 0.0);
            }
            residual = residual
                .max((at(c) - at(a) - at(b)).abs())
                .max((at(c) - at(d)).abs());
        }
    }
    assert!(
        positive.iter().all(|&n| n > 8) && residual < 2e-6,
        "wrong shell ownership: {positive:?}, max linear residual {residual}"
    );
    println!(
        "MULTIPLE_SHELLS red-channel pixels per shell {positive:?}, max linear residual {residual}"
    );
    Ok(())
}

fn main() -> R<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !matches!(args.len(), 1 | 2 | 4 | 5)
        || (args.len() == 2
            && ![
                "--two-roots",
                "--distinct-roots",
                "--punctual-rig",
                "--mixed-finite-rig",
                "--multiple-receivers",
                "--multiple-shells",
            ]
            .iter()
            .any(|mode| args[1] == *mode))
        || (args.len() == 5 && args[4] != "--admission-only")
    {
        return Err(
            "usage: penumbra_tiled_delta_mesh OUT_DIR [--two-roots | --distinct-roots | --punctual-rig | --mixed-finite-rig | --multiple-receivers | --multiple-shells | GLASS_PACKET SUPPORT_PACKET RECEIVER_JSON [--admission-only]]"
                .into(),
        );
    }
    let out = Path::new(&args[0]);
    fs::create_dir(out)?;
    if args.len() == 2 {
        return if args[1] == "--punctual-rig" {
            run_punctual_rig(out)
        } else if args[1] == "--mixed-finite-rig" {
            run_mixed_finite_rig(out)
        } else if args[1] == "--multiple-receivers" {
            run_multiple_receivers(out)
        } else if args[1] == "--multiple-shells" {
            run_multiple_shells(out)
        } else {
            run_spotlight_roots(out, args[1] == "--distinct-roots")
        };
    }
    if args.len() >= 4 {
        return run_retained(out, &args);
    }
    let r: ImageRequest = serde_json::from_value(json!({
        "width":W,"height":H,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":[3.1,2.1,-22.0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,
                  "distance":2.5,"fov":0.033}
    }))?;
    let h = wavefront::tiled_delta_mesh_witness_host("Measured receiver".into(), None, None)?;
    let old = wavefront::tiled_final_host_with_rectangular_glass()?;
    let point = options(None)?;
    assert!(
        old.prepare_submission(
            scene(2, None, false)?,
            r.clone(),
            point,
            None,
            CancelToken::default()
        )
        .err()
        .ok_or("ordinary renderer admitted mesh delta")?
        .message
        .contains("point/spot")
    );
    let analytic = wavefront::finite_slab_transmission_benchmark_host()?;
    let a = submit(
        &analytic,
        out,
        "analytic-slab",
        1,
        scene(0, None, false)?,
        &r,
        point,
    )?;
    let v = submit(
        &h,
        out,
        "discovered-slab",
        2,
        scene(1, None, false)?,
        &r,
        point,
    )?;
    let (am, ac) = inspect(&a);
    let (vm, vc) = inspect(&v);
    assert_eq!(ac, W * H);
    assert!(vc >= W * H - 2, "missed declared glass mesh paths: {vc}");
    let discrepancy = am
        .into_iter()
        .zip(vm)
        .map(|(x, y)| (x - y).abs())
        .fold(0., f64::max);
    assert!(
        discrepancy < 5e-5,
        "planar witness differs from analytic {am:?} vs {vm:?}"
    );

    let c = submit(
        &h,
        out,
        "discovered-curved",
        3,
        scene(2, None, false)?,
        &r,
        point,
    )?;
    let reverse = submit(
        &h,
        out,
        "reversed-curved",
        4,
        scene(2, None, true)?,
        &r,
        point,
    )?;
    assert_eq!(c, reverse);
    let (cm, cc) = inspect(&c);
    assert!(
        cc > W * H * 8 / 10 && cm[0] > 0.001,
        "no reliable curved witness {cc} {cm:?}"
    );

    let blocked = submit(
        &h,
        out,
        "blocked-curved",
        5,
        scene(2, Some(-17.), false)?,
        &r,
        point,
    )?;
    assert_eq!(inspect(&blocked), ([0.; 3], 0));
    let caustic_blocked = submit(
        &h,
        out,
        "blocked-after-glass",
        8,
        scene(2, Some(17.), false)?,
        &r,
        point,
    )?;
    assert_eq!(inspect(&caustic_blocked), ([0.; 3], 0));
    assert!(
        h.prepare_submission(
            scene(2, Some(0.), false)?,
            r.clone(),
            point,
            None,
            CancelToken::default()
        )
        .err()
        .ok_or("an unknown opaque body was allowed inside the glass")?
        .message
        .contains("overlapping")
    );
    let outside = submit(
        &h,
        out,
        "spot-outside",
        6,
        scene(2, None, false)?,
        &r,
        options(Some([1., 0., 0.]))?,
    )?;
    assert_eq!(inspect(&outside), ([0.; 3], 0));
    let inside = submit(
        &h,
        out,
        "spot-inside",
        7,
        scene(2, None, false)?,
        &r,
        options(Some([0., 0., -1.]))?,
    )?;
    assert!(inspect(&inside).0[0] > 0.001);
    println!(
        "TILED_DELTA_MESH_PASS slab_pixels={vc} curved_pixels={cc} planar_mean_error={discrepancy:.9e} blocked_and_outside=0 curved_mean_rgb={cm:?}"
    );
    Ok(())
}
