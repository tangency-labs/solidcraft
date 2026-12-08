//! Opus V: four additive benchmarks and a private native derivative of Opus IV.
//! Builds and renders additions without presenting their previews as the full scene.
#[path = "penumbra_opus_v/stations.rs"]
mod stations;
#[path = "penumbra_opus_v/vehicle.rs"]
mod vehicle;

use serde_json::{Value, json};
use solidcraft_engine::{
    Session,
    doc::{FeatureKind, MeshData, appearance::Look, pbr_appearance::PbrParameters},
};
use solidcraft_geom::{MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{self, CancelToken, ErrorCode, ImageHost, ImageRequest, JobError, JobHandle, JobId, JobOptions, JobStatus, Phase},
};
use solidcraft_viewport::Camera;
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs,
    io::Write,
    path::Path,
    time::{Duration, Instant},
};
type R<T> = Result<T, Box<dyn Error>>;
const WORKER_RETIRE_BUDGET: Duration = Duration::from_secs(5);
const GROUPS: [&str; 5] = ["optical", "materials", "mechanical", "vehicle", "backdrop"];

fn req(camera: Camera, width: u32, height: u32) -> ImageRequest {
    ImageRequest {
        width,
        height,
        camera,
        transparent_background: false,
        background: [13, 16, 24],
        studio_weights: None,
        environment: None,
        textures: None,
        raytrace: None,
        integrator: Default::default(),
    }
}
fn camera_overview(p: Vec3) -> Camera {
    Camera { target: p, yaw: -0.50, pitch: 0.73, distance: 2820., fov: 0.55, ..Default::default() }
}
fn overview_options() -> R<JobOptions> {
    Ok(serde_json::from_value(json!({"samples":12,"max_depth":10,"seed":2036,"linear_exr":true,"tone_map":"aces_fitted",
            "lighting":{"environment":[0.47,0.52,0.62],"area_lights":[
            {"center":[-420.,-420.,1100.],"u":[430.,0.,0.],"v":[0.,-220.,0.],"radiance":[4.2,3.8,3.3]},
            {"center":[525.,440.,960.],"u":[320.,0.,0.],"v":[0.,-280.,0.],"radiance":[2.0,3.0,4.7]}]}}))?)
}
fn generic_frame(v: &Value, p: &str) -> R<usize> {
    let f = v["frames"].as_array().ok_or("missing vehicle timeline")?;
    let i = match p {
        "overview" => f.iter().position(|q| q["up"][2].as_f64().unwrap_or(1.) < -0.5),
        "jump" => f.iter().position(|q| q["contact"] == false).map(|i| i + 4),
        "loop" => f.iter().position(|q| q["up"][2].as_f64().unwrap_or(1.) < -0.97),
        _ => Some(0),
    }
    .filter(|&i| i < f.len())
    .ok_or("timeline misses required benchmark pose")?;
    Ok(i)
}
fn chicane_parts(v: &Value) -> R<Vec<ProductMesh>> {
    let markers = v["optic_markers"].as_array().ok_or("missing chicane markers")?;
    if !matches!(v["schema"].as_str(), Some("opus-v-vehicle-v2" | "opus-v-vehicle-v3")) || markers.len() != 3 {
        return Err("regenerate Opus V vehicle telemetry for the optical chicane".into());
    }
    let mut parts = Vec::new();
    for (marker, kind) in markers.iter().zip(["prism", "lens", "filter"]) {
        if marker["kind"] != kind {
            return Err("unexpected optical chicane marker".into());
        }
        let [x, y, z]: [f64; 3] = serde_json::from_value(marker["center_mm"].clone())?;
        if [x, y, z].iter().any(|x| !x.is_finite() || x.abs() > 1000.) {
            return Err("invalid optical chicane pose".into());
        }
        let mut m = stations::race_optic(kind, Vec3::new(x, y, z))?;
        parts.append(&mut m);
    }
    Ok(parts)
}

fn chicane_shot(v: &Value, through_glass: bool) -> R<(ProductScene, Camera, JobOptions)> {
    let frames = v["frames"].as_array().ok_or("missing vehicle timeline")?;
    let marker = if through_glass { 1 } else { 0 };
    let [x, y, z]: [f64; 3] = serde_json::from_value(v["optic_markers"][marker]["center_mm"].clone())?;
    let optical_center = Vec3::new(x, y, z);
    let pos = |f: &Value| -> Option<Vec3> {
        let [x, y, z] = serde_json::from_value::<[f64; 3]>(f["position_mm"].clone()).ok()?;
        Some(Vec3::new(x, y, z))
    };
    let (index, car) = frames
        .iter()
        .enumerate()
        .filter(|(_, f)| f["phase"] == "optical_chicane")
        .filter_map(|(i, f)| Some((i, pos(f)?)))
        .min_by(|(_, a), (_, b)| ((*a - optical_center).len()).total_cmp(&((*b - optical_center).len())))
        .ok_or("missing optical chicane frame")?;
    let (mut scene, _, mut options) = vehicle::station(v, index, false, true)?;
    scene.meshes.extend(chicane_parts(v)?);
    let target = if through_glass { optical_center } else { car + (optical_center - car) * 0.30 };
    let eye = if through_glass {
        let ray = (optical_center - car).normalized().ok_or("coincident car and lens")?;
        optical_center + ray * 115.
    } else {
        car + Vec3::new(110., 124., 80.)
    };
    let d = eye - target;
    let distance = d.len();
    let camera = Camera {
        target,
        yaw: (-d.x).atan2(-d.y),
        pitch: (d.z / distance).asin(),
        distance,
        fov: if through_glass { 0.44 } else { 0.59 },
        ..Default::default()
    };
    if (camera.eye() - eye).len() > 1e-8 {
        return Err("chicane camera orientation did not reconstruct its eye".into());
    }
    options.samples = 48;
    options.max_depth = 12;
    Ok((vehicle::scene(scene.meshes), camera, options))
}

fn ground_route(v: &Value) -> bool {
    v["schema"] == "opus-v-vehicle-v3" && v["layout"] == "perimeter"
}

fn race_translation(v: &Value, floor: f64) -> Vec3 {
    // All non-acrobatic road sections use BASE = 52 mm in the timeline.
    // On the stage they sit 21 mm above the floor, not 550 mm in the air.
    Vec3::new(-90., 0., if ground_route(v) { floor + 21. - 52. } else { 550. })
}

fn style_groups(v: &Value, phase: f64, floor_z: f64) -> R<Vec<(String, ProductScene)>> {
    let mut groups = Vec::new();
    let ground = ground_route(v);
    for (name, offset) in [
        ("optical", Vec3::new(-1040., -105., 15.)),
        ("materials", Vec3::new(-18., if ground { 530. } else { 440. }, 12.)),
        ("mechanical", Vec3::new(if ground { 872. } else { 774. }, 105., 15.)),
    ] {
        let (s, _, _) = stations::station(name, phase)?;
        let bodies = s
            .meshes
            .into_iter()
            .enumerate()
            .map(|(i, mut body)| {
                body.name = format!("Opus V - {name} {i:03}: {}", body.name);
                vehicle::translate(body, offset)
            })
            .collect();
        groups.push((name.into(), vehicle::scene(bodies)));
    }
    let shift = race_translation(v, floor_z);
    let frame = if ground {
        let candidates = v["frames"]
            .as_array()
            .ok_or("missing perimeter frames")?
            .iter()
            .enumerate()
            .filter(|(_, pose)| pose["phase"] == "optical_chicane")
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        *candidates.get(candidates.len() / 2).ok_or("missing perimeter chicane pose")?
    } else {
        generic_frame(v, "overview")?
    };
    let (race, _, _) = vehicle::station_on_floor(v, frame, true, false, ground.then_some(floor_z - shift.z + 0.1))?;
    let race = vehicle::scene(race.meshes.into_iter().chain(chicane_parts(v)?).map(|p| vehicle::translate(p, shift)).collect());
    groups.push(("vehicle".into(), race));
    groups.push(("backdrop".into(), vehicle::scene(vehicle::checkerboard(-90., 0., floor_z, 110., 28, 18)?)));
    let unique: BTreeSet<_> = groups.iter().flat_map(|(_, s)| s.meshes.iter().map(|p| &p.name)).collect();
    if unique.len() != groups.iter().map(|(_, s)| s.meshes.len()).sum::<usize>() {
        return Err("duplicate extension body names".into());
    }
    Ok(groups)
}
fn export(host: &ImageHost, out: &Path, name: &str, id: u64, scene: ProductScene, r: ImageRequest, o: JobOptions) -> R<()> {
    let started = Instant::now();
    let count = scene.meshes.len();
    let prepared = host.prepare_submission(scene, r, o, None, CancelToken::default()).map_err(|e| format!("{name} native preflight: {e}"))?;
    let a = prepared.admission();
    let j = host.submit_prepared(JobId { session: 2609, serial: id, generation: 1 }, 1, prepared)?;
    let st = wait_or_retire(host, &j, Duration::from_secs(110))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{name}: {:?}", st.error).into());
    }
    let frame = j.frame()?.ok_or("missing native frame")?;
    fs::write(out.join(format!("{name}.png")), frame.png())?;
    fs::write(out.join(format!("{name}.exr")), frame.linear_exr().ok_or("missing native linear master")?)?;
    fs::write(
        out.join(format!("{name}.json")),
        serde_json::to_vec_pretty(&json!({"native_render":true,"extension_only":true,
        "bodies":count,"triangles":a.triangles,"elapsed_s":started.elapsed().as_secs_f64()}))?,
    )?;
    Ok(())
}
/// Wait for the job's *work* barrier, not just its terminal phase. The status lock
/// can be held while a driver releases work, so it must not control this deadline.
/// This fixture owns its host: after timeout, stop that host instead of admitting
/// another frame alongside work we could not retire.
fn wait_or_retire(host: &ImageHost, job: &JobHandle, timeout: Duration) -> job::Result<JobStatus> {
    let started = Instant::now();
    while !job.work_released() {
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            let stopped = host.close(WORKER_RETIRE_BUDGET);
            return Err(JobError::new(ErrorCode::TimedOut, format!("render wait timed out; fixture host retired: {stopped}")));
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
    job.status()
}

fn record_preview_failure(out: &Path, name: &str, failure: Box<dyn Error>) -> R<()> {
    fs::write(out.join(format!("{name}-failure.json")), serde_json::to_vec_pretty(&json!({"actual_error":failure.to_string()}))?)?;
    if failure.downcast_ref::<JobError>().is_some_and(|e| e.code == ErrorCode::TimedOut) {
        return Err(failure);
    }
    Ok(())
}

fn render_extensions(v: &Value, out: &Path) -> R<()> {
    let host = wavefront::tiled_final_host()?;
    // Separate frames retain each station's authored light/camera. The
    // combined preview then exercises all additions under a common studio.
    for (i, (name, phase)) in [
        ("vehicle-overview", 0.0),
        ("vehicle-loop", 0.0),
        ("vehicle-jump", 0.0),
        ("chicane-trackside", 0.0),
        ("chicane-through-lens", 0.0),
        ("optical", 0.23),
        ("materials", 0.39),
        ("mechanical", 0.45),
    ]
    .into_iter()
    .enumerate()
    {
        let (scene, cam, options) = if let Some(mode) = name.strip_prefix("vehicle-") {
            vehicle::station(v, generic_frame(v, mode)?, mode == "overview", true)?
        } else if name.starts_with("chicane-") {
            chicane_shot(v, name == "chicane-through-lens")?
        } else {
            stations::station(name, phase)?
        };
        if let Err(e) = export(&host, out, name, i as u64 + 1, scene, req(cam, 560, 336), options) {
            record_preview_failure(out, name, e)?;
        }
    }
    let addition = vehicle::scene(style_groups(v, 0.35, -47.)?.into_iter().flat_map(|(_, s)| s.meshes).collect());
    if let Err(e) = export(&host, out, "all-additions", 99, addition, req(camera_overview(Vec3::new(-90., 25., 270.)), 640, 410), overview_options()?)
    {
        record_preview_failure(out, "all-additions", e)?;
    }
    Ok(())
}
fn mesh_data(p: &ProductMesh) -> MeshData {
    let normals: Vec<_> = if p.mesh.normals.len() == p.mesh.positions.len() {
        p.mesh
            .triangles
            .iter()
            .flatten()
            .flat_map(|&i| {
                let n = p.mesh.normals[i as usize];
                [n.x, n.y, n.z]
            })
            .collect()
    } else {
        Vec::new()
    };
    MeshData {
        name: p.name.clone(),
        positions: p.mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
        triangles: p.mesh.triangles.iter().flatten().copied().collect(),
        corner_normals: normals.into(),
        // These procedural meshes already supply triangles, not imported polygon fans.
        fan_diagonals: Default::default(),
        color: Some(p.color.map(|x| f32::from(x) / 255.)),
    }
}
fn stable_rows(v: &Value) -> R<BTreeMap<String, Value>> {
    v["bodies"]
        .as_array()
        .ok_or("missing body inventory")?
        .iter()
        .map(|v| {
            let mut row = v.clone();
            let k = serde_json::to_string(&row["stable_target"])?;
            row.as_object_mut().ok_or("malformed scene row")?.remove("ordinal");
            Ok((k, row))
        })
        .collect()
}
fn body_count(v: &Value) -> R<u64> {
    v["bodies"].as_array().ok_or("missing body array")?.iter().try_fold(0u64, |sum, b| Ok(sum + b["triangles"].as_u64().ok_or("missing mesh count")?))
}
fn without_new_looks(base: &Value, next: &Value, p: &BTreeSet<String>) -> R<bool> {
    let mut after = next.clone();
    if let Some(b) = after.get_mut("bodies").and_then(Value::as_object_mut) {
        for k in p {
            b.remove(k);
        }
    }
    Ok(*base == after)
}
type BoundsPair = ([f64; 3], [f64; 3]);
fn bound_point([x, y, z]: [f64; 3]) -> R<Vec3> {
    if [x, y, z].into_iter().all(f64::is_finite) { Ok(Vec3::new(x, y, z)) } else { Err("nonfinite perimeter clearance point".into()) }
}
fn bounds_from_points(positions: impl IntoIterator<Item = Vec3>) -> BoundsPair {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in positions {
        for (i, c) in [p.x, p.y, p.z].into_iter().enumerate() {
            lo[i] = lo[i].min(c);
            hi[i] = hi[i].max(c);
        }
    }
    (lo, hi)
}
fn axis_gap(a: BoundsPair, b: BoundsPair) -> f64 {
    (0..3).map(|i| (b.0[i] - a.1[i]).max(a.0[i] - b.1[i])).fold(f64::NEG_INFINITY, f64::max)
}

/// Conservative CAD-specific audit: original body AABBs and each station,
/// individual vehicle triangles and the union of adjacent pose envelopes.
/// The benchmark does not claim a continuous dynamics collision solver.
fn check_perimeter(v: &Value, input: &Value, additions: &[(String, ProductScene)], floor: f64) -> R<Value> {
    if !ground_route(v) {
        return Ok(Value::Null);
    }
    let rows = input["bodies"].as_array().ok_or("missing obstacle bodies")?;
    let mut obstacles: Vec<BoundsPair> = rows
        .iter()
        .map(|body| {
            let lo = serde_json::from_value(body["bounds"]["min"].clone())?;
            let hi = serde_json::from_value(body["bounds"]["max"].clone())?;
            Ok::<_, serde_json::Error>((lo, hi))
        })
        .collect::<Result<_, _>>()?;
    for (label, m) in additions {
        if label == "vehicle" || label == "backdrop" {
            continue;
        }
        for p in &m.meshes {
            let b = p.mesh.bounds();
            obstacles.push(([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]));
        }
    }
    let measured_gap = |bounds| {
        obstacles.iter().copied().enumerate().fold((f64::INFINITY, 0), |best, (index, b)| {
            let d = axis_gap(bounds, b);
            if d < best.0 { (d, index) } else { best }
        })
    };
    let race = additions.iter().find(|(name, _)| name == "vehicle").ok_or("missing vehicle stage")?;
    let mut static_clearance = f64::INFINITY;
    for m in &race.1.meshes {
        for t in &m.mesh.triangles {
            static_clearance = static_clearance.min(measured_gap(bounds_from_points(t.map(|i| m.mesh.positions[i as usize]))).0);
        }
    }
    let mut wheel_clearance = f64::INFINITY;
    let mut limiting = (0, 0);
    let frames = v["frames"].as_array().ok_or("missing vehicle timeline")?;
    let shift = race_translation(v, floor);
    let swept_frame = |f: &Value| -> R<[Vec3; 8]> {
        let at = bound_point(serde_json::from_value(f["position_mm"].clone())?)? + shift;
        let x = bound_point(serde_json::from_value(f["forward"].clone())?)?;
        let z = bound_point(serde_json::from_value(f["up"].clone())?)?;
        let y = z.cross(x);
        Ok(std::array::from_fn(|i| {
            at + x * if i & 1 != 0 { 46. } else { -46. } + y * if i & 2 != 0 { 30. } else { -30. } + z * if i & 4 != 0 { 27. } else { -22. }
        }))
    };
    for (frame, (a, b)) in frames.iter().zip(frames.iter().cycle().skip(1)).enumerate() {
        let (x, y) = (swept_frame(a)?, swept_frame(b)?);
        let (mut lo, mut hi) = bounds_from_points(x.into_iter().chain(y));
        for k in 0..3 {
            lo[k] -= 2.;
            hi[k] += 2.;
        }
        let (gap, obstacle) = measured_gap((lo, hi));
        if gap < wheel_clearance {
            wheel_clearance = gap;
            limiting = (frame, obstacle);
        }
    }
    if static_clearance < 3. || wheel_clearance < 3. {
        return Err(format!(
            "ground circuit clearance requires 3 mm: static {static_clearance:.3} mm; sampled car {wheel_clearance:.3} mm at {limiting:?}"
        )
        .into());
    }
    Ok(json!({"layout":"perimeter","static_aabb_gap_mm":static_clearance,"sampled_car_aabb_gap_mm":wheel_clearance,
        "source_bodies":rows.len(),"station_and_source_bounds":obstacles.len(),
        "car_intervals":frames.len(),"normal_road_above_floor_mm":21.}))
}

fn add_extension(input: &Path, v: &Value, out: &Path) -> R<()> {
    // Do not save anything to the input path. Create one distinct derivative,
    // verify it reopens, then attempt the official saved setup.
    let original_bytes = fs::read(input)?;
    let mut original = Session::new(solidcraft_io::read_design(&original_bytes)?);
    let source_scene = original.execute("render.scene", &json!({}))?;
    let source_setup = original.execute("render.settings.get", &json!({"name":"OPUS Master"}))?;
    let rows = stable_rows(&source_scene)?;
    if rows.len() != 511 || body_count(&source_scene)? != 729874 {
        return Err("input is not the expected complete Opus IV archive".into());
    }
    let old_features = original.doc.features.clone();
    let old_looks = serde_json::to_value(&original.doc.appearances)?;
    let old_render = serde_json::to_value(&original.doc.render)?;
    let mut new_doc = (*original.doc).clone();
    let [_, _, base_floor]: [f64; 3] = serde_json::from_value(source_scene["bounds"]["min"].clone())?;
    if !base_floor.is_finite() {
        return Err("benchmark source has no finite bottom bound".into());
    }
    // Keep the new stage floor below the actual preserved assembly; it
    // must not cover lower native parts or create a synthetic intersection.
    let floor_z = (-47.0_f64).min(base_floor - 2.0);
    let additions = style_groups(v, 0.35, floor_z)?;
    let route_audit = check_perimeter(v, &source_scene, &additions, floor_z)?;
    let mut extra_names = BTreeSet::new();
    let mut optical_new = BTreeMap::new();
    let mut coatings = BTreeMap::new();
    for (group, scene) in &additions {
        for b in &scene.meshes {
            assert!(extra_names.insert(b.name.clone()));
            let mut look = Look::custom(b.color, b.opacity);
            if let Some(s) = b.surface {
                look.pbr = Some(PbrParameters::new(s.metallic(), s.roughness(), s.dielectric_ior()).map_err(|e| format!("{e:?}"))?);
                if let Some(c) = s.clear_coat() {
                    coatings.insert(b.name.clone(), json!({"weight":c.weight(),"roughness":c.roughness(),"ior":c.ior()}));
                }
            }
            if let Some(t) = b.transmission {
                let [r, g, q] = [t.extinction().x, t.extinction().y, t.extinction().z];
                let ior = b.surface.ok_or("optical material missing real IOR")?.dielectric_ior();
                let mut value = json!({"ior":ior,"absorption_per_mm":[r,g,q],"boundary":"closed_mesh","thickness_mm":0.,
                         "shadow_transmission":t.shadow_transmission()});
                if let Some(model) = t.model() {
                    value["model"] = serde_json::to_value(model)?;
                }
                optical_new.insert(b.name.clone(), value);
            }
            assert!(new_doc.appearances.bodies.insert(b.name.clone(), look).is_none());
        }
        new_doc.add_feature(
            FeatureKind::MeshImport { file: "Opus V procedural additions".into(), meshes: scene.meshes.iter().map(mesh_data).collect() },
            Some(&format!("Opus V | {group}")),
        )?;
    }
    assert_eq!(&new_doc.features[..old_features.len()], &old_features);
    assert!(without_new_looks(&old_looks, &serde_json::to_value(&new_doc.appearances)?, &extra_names)?);
    assert_eq!(old_render, serde_json::to_value(&new_doc.render)?);
    let mut derivative = Session::new(new_doc);
    let derived_scene = derivative.execute("render.scene", &json!({}))?;
    let new_rows = stable_rows(&derived_scene)?;
    assert!(rows.iter().all(|(id, row)| new_rows.get(id) == Some(row)));
    assert_eq!(new_rows.len(), rows.len() + extra_names.len());
    let mut setup = source_setup["setup"].clone();
    let camera_z = if ground_route(v) { 130. } else { 310. };
    let mut overview = camera_overview(Vec3::new(-90., 22., camera_z));
    if ground_route(v) {
        overview.fov = 0.61;
    }
    setup["camera"] = serde_json::to_value(overview)?;
    setup["width"] = 3840.into();
    setup["height"] = 2160.into();
    setup["job"]["options"]["samples"] = 24.into();
    setup["job"]["options"]["linear_exr"] = true.into();
    for b in derived_scene["bodies"].as_array().ok_or("missing derivative inventory")? {
        let name = b["name"].as_str().ok_or("missing derivative body name")?;
        if let Some(optics) = optical_new.remove(name) {
            assert_ne!(b["stable_target"], Value::Null);
            setup["optics"].as_array_mut().ok_or("missing inherited optics")?.push(json!({
                "target":b["stable_target"],"optics":optics}));
        }
        if let Some(coat) = coatings.remove(name) {
            setup["coats"].as_array_mut().ok_or("missing inherited coatings")?.push(json!({
                "target":b["stable_target"],"coat":coat}));
        }
    }
    assert!(optical_new.is_empty() && coatings.is_empty());
    derivative.execute("render.settings.set", &json!({"name":"Opus V","set":setup}))?;
    let bytes = solidcraft_io::write_design_container(&derivative.doc)?;
    let mut reopen = Session::new(solidcraft_io::read_design(&bytes)?);
    let saved = reopen.execute("render.scene", &json!({}))?;
    assert_eq!(stable_rows(&saved)?, new_rows);
    assert_eq!(reopen.execute("render.settings.get", &json!({"name":"OPUS Master"}))?, source_setup);
    let artifact = out.join("Opus V.sc");
    fs::OpenOptions::new().create_new(true).write(true).open(&artifact)?.write_all(&bytes)?;
    assert_eq!(fs::read(input)?, original_bytes, "the original was not to be edited");
    let provenance = json!({
        "name":"Opus V","base_bodies":rows.len(),"base_triangles":729874,"added_bodies":extra_names.len(),
        "total_triangles":body_count(&saved)?,"groups":GROUPS,"original_unchanged":true,
        "original_saved_setup_unchanged":true,"phase":0.35,"road_clearance":route_audit
    });
    write_whole_scene_receipt(out, provenance, || check_whole_scene(&mut reopen, out, wavefront::tiled_final_host().map_err(Into::into)))
}

fn write_whole_scene_receipt(out: &Path, mut provenance: Value, check: impl FnOnce() -> (Value, R<()>)) -> R<()> {
    let (attempt, outcome) = check();
    provenance["whole_scene_check"] = attempt;
    fs::write(out.join("whole-scene.json"), serde_json::to_vec_pretty(&provenance)?)?;
    outcome
}

fn check_whole_scene(session: &mut Session, out: &Path, host: R<ImageHost>) -> (Value, R<()>) {
    let input = json!({"setup":"Opus V","experimental_executor":"wavefront_v2"});
    let mut receipt = json!({"admitted":false,"whole_render_started":false,"exports":{"png":false,"exr":false}});
    let mut stage = "host";
    let result = (|| -> R<()> {
        let host = host?;
        session.register_render_job_host(host.clone())?;
        stage = "preflight";
        session.execute("render.preflight", &input)?;
        receipt["admitted"] = true.into();
        stage = "start";
        let started = session.execute("render.start", &input)?;
        receipt["whole_render_started"] = true.into();
        stage = "job_handle";
        let handle = (|| -> R<JobHandle> {
            let id = serde_json::from_value(started["job"].clone())?;
            Ok(session.render_job_handle(id)?)
        })();
        let job = match handle {
            Ok(job) => job,
            Err(error) => {
                receipt["worker_retired"] = host.close(WORKER_RETIRE_BUDGET).into();
                return Err(error);
            }
        };
        stage = "wait";
        let status = wait_or_retire(&host, &job, Duration::from_secs(120))?;
        receipt["status"] = format!("{:?}", status.progress.phase).into();
        if status.progress.phase != Phase::Completed {
            stage = "render";
            return Err(status.error.map_or_else(|| "render ended without a completed image".into(), Into::into));
        }
        for (format, name) in [("png", "Opus V.png"), ("exr", "Opus V.exr")] {
            stage = if format == "png" { "export_png" } else { "export_exr" };
            session.execute("render.export", &json!({"job":job.id(),"format":format,"path":out.join(name)}))?;
            receipt["exports"][format] = true.into();
        }
        Ok(())
    })();
    if let Err(error) = &result {
        receipt["failed_stage"] = stage.into();
        let field = if stage == "preflight" { "actual_first_refusal" } else { "actual_error" };
        receipt[field] = error.to_string().into();
    }
    // A measured preflight refusal is an expected diagnostic, not a failed
    // attempt to execute the command. Other failures retain a nonzero exit.
    (receipt, if stage == "preflight" { Ok(()) } else { result })
}

fn main() -> R<()> {
    solidcraft_engine_app::install();
    let a: Vec<_> = std::env::args_os().collect();
    if !(a.len() == 4 || a.len() == 5) {
        return Err("usage: penumbra_opus_v render VEHICLE_JSON NEW_DIR | compose VEHICLE_JSON NEW_DIR OPUS_IV.sc".into());
    }
    let v: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    let output = Path::new(&a[3]);
    fs::create_dir(output)?;
    if a[1] == "render" && a.len() == 4 {
        return render_extensions(&v, output);
    }
    if a[1] == "compose" && a.len() == 5 {
        return add_extension(Path::new(&a[4]), &v, output);
    }
    Err("invalid Opus V command".into())
}

#[cfg(test)]
mod qualification_tests {
    use super::*;

    #[test]
    fn timed_out_preview_retires_its_lease_before_returning() -> R<()> {
        // No GPU or timing race: a cooperative host cannot execute queued work
        // until pumped, and this test never pumps it.
        let host = ImageHost::cooperative();
        let prepared = host.prepare_submission(
            ProductScene { meshes: Vec::new(), bounds: solidcraft_geom::Aabb3::EMPTY },
            req(Camera::default(), 8, 8),
            JobOptions::default(),
            None,
            CancelToken::default(),
        )?;
        let job = host.submit_prepared(JobId { session: 2610, serial: 1, generation: 1 }, 1, prepared)?;
        assert!(!job.work_released());
        let error = wait_or_retire(&host, &job, Duration::ZERO).expect_err("queued fixture must time out");
        assert_eq!(error.code, ErrorCode::TimedOut);
        assert!(job.work_released());
        assert_eq!(job.status()?.progress.phase, Phase::Cancelled);
        assert!(job.frame()?.is_none());
        Ok(())
    }

    #[test]
    fn host_failure_writes_the_derivative_receipt_without_claiming_a_render() -> R<()> {
        let serial = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let out = std::env::temp_dir().join(format!("penumbra-receipt-{}-{serial}", std::process::id()));
        fs::create_dir(&out)?;
        let result = (|| -> R<()> {
            let mut session = Session::new(Default::default());
            let failure = write_whole_scene_receipt(&out, json!({"original_unchanged":true}), || {
                check_whole_scene(&mut session, &out, Err("synthetic host refusal".into()))
            })
            .expect_err("host failure must retain a nonzero command result");
            assert_eq!(failure.to_string(), "synthetic host refusal");
            let receipt: Value = serde_json::from_slice(&fs::read(out.join("whole-scene.json"))?)?;
            let attempt = &receipt["whole_scene_check"];
            assert_eq!(receipt["original_unchanged"], true);
            assert_eq!(attempt["failed_stage"], "host");
            assert_eq!(attempt["actual_error"], "synthetic host refusal");
            assert_eq!(attempt["whole_render_started"], false);
            assert_eq!(attempt["exports"], json!({"png":false,"exr":false}));
            Ok(())
        })();
        fs::remove_dir_all(&out)?;
        result
    }
}
