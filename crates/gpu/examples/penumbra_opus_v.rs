//! Opus V: four additive benchmarks and a private native derivative of Opus IV.
//! Builds and renders additions without presenting their previews as the full scene.
#[path = "penumbra_opus_v/gallery_chase.rs"]
mod gallery_chase;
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
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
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
    Camera {
        target: p,
        yaw: -0.50,
        pitch: 0.73,
        distance: 2820.,
        fov: 0.55,
        ..Default::default()
    }
}
fn overview_options() -> R<JobOptions> {
    Ok(serde_json::from_value(
        json!({"samples":12,"max_depth":10,"seed":2036,"linear_exr":true,"tone_map":"aces_fitted",
            "lighting":{"environment":[0.47,0.52,0.62],"area_lights":[
            {"center":[-420.,-420.,1100.],"u":[430.,0.,0.],"v":[0.,-220.,0.],"radiance":[4.2,3.8,3.3]},
            {"center":[525.,440.,960.],"u":[320.,0.,0.],"v":[0.,-280.,0.],"radiance":[2.0,3.0,4.7]}]}}),
    )?)
}
fn generic_frame(v: &Value, p: &str) -> R<usize> {
    let f = v["frames"].as_array().ok_or("missing vehicle timeline")?;
    let i = match p {
        "overview" => f
            .iter()
            .position(|q| q["up"][2].as_f64().unwrap_or(1.) < -0.5),
        "jump" => f.iter().position(|q| q["contact"] == false).map(|i| i + 4),
        "loop" => f
            .iter()
            .position(|q| q["up"][2].as_f64().unwrap_or(1.) < -0.97),
        _ => Some(0),
    }
    .filter(|&i| i < f.len())
    .ok_or("timeline misses required benchmark pose")?;
    Ok(i)
}
fn chicane_parts(v: &Value) -> R<Vec<ProductMesh>> {
    let markers = v["optic_markers"]
        .as_array()
        .ok_or("missing chicane markers")?;
    if !matches!(
        v["schema"].as_str(),
        Some("opus-v-vehicle-v2" | "opus-v-vehicle-v3")
    ) || markers.len() != 3
    {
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
    let [x, y, z]: [f64; 3] =
        serde_json::from_value(v["optic_markers"][marker]["center_mm"].clone())?;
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
        .min_by(|(_, a), (_, b)| {
            ((*a - optical_center).len()).total_cmp(&((*b - optical_center).len()))
        })
        .ok_or("missing optical chicane frame")?;
    let (mut scene, _, mut options) = vehicle::station(v, index, false, true)?;
    scene.meshes.extend(chicane_parts(v)?);
    let target = if through_glass {
        optical_center
    } else {
        car + (optical_center - car) * 0.30
    };
    let eye = if through_glass {
        let ray = (optical_center - car)
            .normalized()
            .ok_or("coincident car and lens")?;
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
    Vec3::new(
        -90.,
        0.,
        if ground_route(v) {
            floor + 21. - 52.
        } else {
            550.
        },
    )
}

fn style_groups(v: &Value, phase: f64, floor_z: f64) -> R<Vec<(String, ProductScene)>> {
    let mut groups = Vec::new();
    let ground = ground_route(v);
    for (name, offset) in [
        ("optical", Vec3::new(-1040., -105., 15.)),
        (
            "materials",
            Vec3::new(-18., if ground { 530. } else { 440. }, 12.),
        ),
        (
            "mechanical",
            Vec3::new(if ground { 872. } else { 774. }, 105., 15.),
        ),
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
        *candidates
            .get(candidates.len() / 2)
            .ok_or("missing perimeter chicane pose")?
    } else {
        generic_frame(v, "overview")?
    };
    let (race, _, _) = vehicle::station_on_floor_weather(
        v,
        frame,
        true,
        false,
        ground.then_some(floor_z - shift.z + 0.1),
        phase,
    )?;
    let race = vehicle::scene(
        race.meshes
            .into_iter()
            .chain(chicane_parts(v)?)
            .map(|p| vehicle::translate(p, shift))
            .collect(),
    );
    groups.push(("vehicle".into(), race));
    groups.push((
        "backdrop".into(),
        vehicle::scene(if ground {vehicle::graphite_sweep(-90.,0.,floor_z)?}
            else {vehicle::checkerboard(-90.,0.,floor_z,110.,28,18)?}),
    ));
    let unique: BTreeSet<_> = groups
        .iter()
        .flat_map(|(_, s)| s.meshes.iter().map(|p| &p.name))
        .collect();
    if unique.len() != groups.iter().map(|(_, s)| s.meshes.len()).sum::<usize>() {
        return Err("duplicate extension body names".into());
    }
    Ok(groups)
}
fn export(
    host: &ImageHost,
    out: &Path,
    name: &str,
    id: u64,
    scene: ProductScene,
    r: ImageRequest,
    o: JobOptions,
) -> R<()> {
    let started = Instant::now();
    let count = scene.meshes.len();
    let prepared = host
        .prepare_submission(scene, r, o, None, CancelToken::default())
        .map_err(|e| format!("{name} native preflight: {e}"))?;
    let a = prepared.admission();
    let j = host.submit_prepared(
        JobId {
            session: 2609,
            serial: id,
            generation: 1,
        },
        1,
        prepared,
    )?;
    let st = j.wait_timeout(Duration::from_secs(110))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{name}: {:?}", st.error).into());
    }
    let frame = j.frame()?.ok_or("missing native frame")?;
    fs::write(out.join(format!("{name}.png")), frame.png())?;
    fs::write(
        out.join(format!("{name}.exr")),
        frame.linear_exr().ok_or("missing native linear master")?,
    )?;
    fs::write(
        out.join(format!("{name}.json")),
        serde_json::to_vec_pretty(&json!({"native_render":true,"extension_only":true,
        "bodies":count,"triangles":a.triangles,"elapsed_s":started.elapsed().as_secs_f64()}))?,
    )?;
    Ok(())
}
/// A serviceable material review uses the same mesh builders as the real
/// Opus derivative but keeps its close-up explicitly out of scene context.
fn render_gallery_detail(kind:&str,out:&Path)->R<()> {
    let profile=kind=="robot_profile";
    let asset=if profile {"robot"} else {kind};
    let mut parts=stations::perimeter_props(asset,asset)?;
    let (lo,hi)=bounds_from_points(parts.iter().flat_map(|b|b.mesh.positions.iter().copied()));
    let d=(0..3).map(|k|hi[k]-lo[k]).fold(0.,f64::max);
    if !d.is_finite() || !(10. ..=1000.).contains(&d) {return Err("invalid gallery review bounds".into());}
    parts.extend(vehicle::checkerboard(0.,0.,lo[2]-0.2,d,6,6)?);
    let mid=|k:usize|(lo[k]+hi[k])*0.5;
    let cam=Camera{target:Vec3::new(mid(0),mid(1),mid(2)),yaw:if profile {1.38} else {-0.32},
        pitch:if asset=="robot" {0.24} else {0.45},distance:d*2.50,fov:0.51,..Default::default()};
    let light=serde_json::from_value(json!({"samples":64,"max_depth":6,
        "seed":2036,"linear_exr":true,"tone_map":"aces_fitted","lighting":{
        "environment":[0.18,0.19,0.21],"area_lights":[
            {"center":[-d*1.25,-d,d*2.2],"u":[d*0.9,0.,0.],"v":[0.,-d*0.65,0.],"radiance":[3.9,3.8,3.55]},
            {"center":[d,d*0.85,d*1.8],"u":[d*0.65,0.,0.],"v":[0.,-d*0.65,0.],"radiance":[2.0,2.4,2.8]}
        ]}}))?;
    let host=wavefront::tiled_final_host()?;
    export(&host,out,kind,999,vehicle::scene(parts),req(cam,1280,1024),light)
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
        if let Err(e) = export(
            &host,
            out,
            name,
            i as u64 + 1,
            scene,
            req(cam, 560, 336),
            options,
        ) {
            fs::write(
                out.join(format!("{name}-failure.json")),
                serde_json::to_vec_pretty(&json!({"actual_error":e.to_string()}))?,
            )?;
        }
    }
    let addition = vehicle::scene(
        style_groups(v, 0.35, -47.)?
            .into_iter()
            .flat_map(|(_, s)| s.meshes)
            .collect(),
    );
    if let Err(e) = export(
        &host,
        out,
        "all-additions",
        99,
        addition,
        req(camera_overview(Vec3::new(-90., 25., 270.)), 640, 410),
        overview_options()?,
    ) {
        fs::write(
            out.join("all-additions-failure.json"),
            serde_json::to_vec_pretty(&json!({"actual_error":e.to_string()}))?,
        )?;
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
        positions: p
            .mesh
            .positions
            .iter()
            .flat_map(|p| [p.x, p.y, p.z])
            .collect(),
        triangles: p.mesh.triangles.iter().flatten().copied().collect(),
        corner_normals: normals.into(),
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
            row.as_object_mut()
                .ok_or("malformed scene row")?
                .remove("ordinal");
            Ok((k, row))
        })
        .collect()
}
fn body_count(v: &Value) -> R<u64> {
    v["bodies"]
        .as_array()
        .ok_or("missing body array")?
        .iter()
        .try_fold(0u64, |sum, b| {
            Ok(sum + b["triangles"].as_u64().ok_or("missing mesh count")?)
        })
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
    if [x, y, z].into_iter().all(f64::is_finite) {
        Ok(Vec3::new(x, y, z))
    } else {
        Err("nonfinite perimeter clearance point".into())
    }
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
    (0..3)
        .map(|i| (b.0[i] - a.1[i]).max(a.0[i] - b.1[i]))
        .fold(f64::NEG_INFINITY, f64::max)
}

fn swept_car_bounds(v:&Value,floor:f64)->R<Vec<BoundsPair>> {
    let frames=v["frames"].as_array().ok_or("missing vehicle timeline")?;
    let shift=race_translation(v,floor);
    let at = |f:&Value| -> R<[Vec3;8]> {
        let at=bound_point(serde_json::from_value(f["position_mm"].clone())?)?+shift;
        let x=bound_point(serde_json::from_value(f["forward"].clone())?)?;
        let z=bound_point(serde_json::from_value(f["up"].clone())?)?;
        let y=z.cross(x);
        Ok(std::array::from_fn(|i|at
            +x*if i&1!=0 {46.} else {-46.}
            +y*if i&2!=0 {30.} else {-30.}
            +z*if i&4!=0 {27.} else {-22.}))
    };
    frames.iter().zip(frames.iter().cycle().skip(1)).map(|(a,b)| {
        let (mut lo,mut hi)=bounds_from_points(at(a)?.into_iter().chain(at(b)?));
        for k in 0..3 {lo[k]-=2.;hi[k]+=2.;}
        Ok((lo,hi))
    }).collect()
}

/// Add material and display props only after measuring the real saved stage.
const SCATTER_LABEL: &str = "perimeter scatter batches";
type ScatterSite = (f64, f64, f64, u32);

#[derive(Clone, Copy)]
struct ScatterKind {
    extra: usize,
    preserved: usize,
    radius: f64,
    height: f64,
    seed: u64,
    grove: bool,
}
const WOOD_SCATTER: ScatterKind = ScatterKind {
    extra: 178,
    preserved: 78,
    radius: 16.,
    height: 18.,
    seed: 1,
    grove: false,
};
const TREE_SCATTER: ScatterKind = ScatterKind {
    extra: 492,
    preserved: 20,
    radius: 20.,
    height: 65.,
    seed: 19,
    grove: true,
};

struct PerimeterAssembly {
    stations: ProductScene,
    batches: ProductScene,
    scatter_bounds: Vec<BoundsPair>,
    stations_audit: Value,
    scatter_audit: Value,
}

fn scatter_sample(n: u64) -> f64 {
    let n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    let n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((n ^ (n >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
}

const SCATTER_COLUMNS: usize = 5;
const SCATTER_SECTORS: usize = SCATTER_COLUMNS * 4;

fn open_scatter_site(
    sector: usize,
    k: u64,
    kind: ScatterKind,
    floor: f64,
    ordinal: usize,
    occupied: &[BoundsPair],
    swept: &[BoundsPair],
    centerline: &[(f64, f64, f64)],
) -> Option<(ScatterSite, BoundsPair)> {
    let left = -2000. + 780. * (sector % SCATTER_COLUMNS) as f64;
    let bottom = -1120. + 700. * (sector / SCATTER_COLUMNS) as f64;
    let seed = kind.seed + ((sector as u64 + 1) << 32);
    let q = |sample| scatter_sample(seed + sample * 0x9e3779b9);
    let (u, v) = (q(2 + 5 * k), q(3 + 5 * k));
    // Loose groves and occasional outliers, rather than a rectangular grid.
    let (u, v) = if kind.grove && k % 5 != 0 && k < 1100 {
        (
            0.31 + 0.38 * q(0) + (u - 0.5) * 0.66,
            0.30 + 0.40 * q(1) + (v - 0.5) * 0.67,
        )
    } else {
        (u, v)
    };
    let x = left + 40. + 700. * u.clamp(0., 1.);
    let y = bottom + 40. + 620. * v.clamp(0., 1.);
    if kind.grove
        && [
            (-620., -491., 164., 85.),
            (40., -569., 207., 96.),
            (-1240., -635., 105., 74.),
        ]
        .into_iter()
        .any(|(cx, cy, a, b)| {
            ((x - cx) / (a + kind.radius)).powi(2) + ((y - cy) / (b + kind.radius)).powi(2) < 1.
        })
    {
        return None;
    } // sightline openings for the road, guitarist and forecourt
    reserve_scatter_site(x, y, kind, floor, ordinal, occupied, swept, centerline)
}

fn reserve_scatter_site(
    x: f64,
    y: f64,
    kind: ScatterKind,
    floor: f64,
    ordinal: usize,
    occupied: &[BoundsPair],
    swept: &[BoundsPair],
    centerline: &[(f64, f64, f64)],
) -> Option<(ScatterSite, BoundsPair)> {
    let r = kind.radius;
    let bounds = (
        [x - r, y - r, floor],
        [x + r, y + r, floor + kind.height + 0.20],
    );
    if occupied.iter().copied().any(|b| axis_gap(bounds, b) < 5.)
        || swept.iter().copied().any(|b| axis_gap(bounds, b) < 8.)
        || centerline.iter().any(|&(cx, cy, _)| {
            let dx = (bounds.0[0] - cx).max(cx - bounds.1[0]).max(0.);
            let dy = (bounds.0[1] - cy).max(cy - bounds.1[1]).max(0.);
            dx.hypot(dy) < 49.
        })
    {
        return None;
    }
    Some(((x, y, floor, (kind.preserved + ordinal) as u32), bounds))
}

fn scatter_plan(
    kind: ScatterKind,
    floor: f64,
    occupied: &mut Vec<BoundsPair>,
    swept: &[BoundsPair],
    centerline: &[(f64, f64, f64)],
    spill: Option<([f64; 3], f64)>,
) -> R<(Vec<ScatterSite>, Vec<BoundsPair>, Vec<usize>)> {
    let mut sites = Vec::with_capacity(kind.extra);
    let mut boxes = Vec::with_capacity(kind.extra);
    let mut histogram = vec![0; SCATTER_SECTORS];
    let mut attempt = [0_u64; SCATTER_SECTORS];
    if let Some((origin, scale)) = spill {
        let mut ground_count = 0;
        // A handful of existing offcut ordinals become the spill in front
        // of the open crate. Every placement still goes through clearance.
        let mut candidates = vec![
            (25., -63.),
            (63., -49.),
            (-15., -77.),
            (46., -106.),
            (85., -79.),
            (-58., -107.),
            (21., -143.),
            (81., -138.),
        ];
        candidates.extend((0..380u64).map(|k| {
            (
                20. + 230. * (scatter_sample(0x6a09e667 + 2 * k) - 0.5),
                -45. - 155. * scatter_sample(0xbb67ae85 + 2 * k + 1),
            )
        }));
        for (dx, dy) in candidates {
            let x = origin[0] + dx * scale;
            let y = origin[1] + dy * scale;
            if let Some((site, bounds)) =
                reserve_scatter_site(x, y, kind, floor, sites.len(), occupied, swept, centerline)
            {
                sites.push(site);
                boxes.push(bounds);
                occupied.push(bounds);
                ground_count += 1;
            }
            if ground_count == 5 {
                break;
            }
        }
        if ground_count < 4 {
            return Err(format!(
                "crate at {origin:?} has {ground_count} clear offcuts, needs four"
            )
            .into());
        }
    }
    // Districts can occupy an entire ground sector. Distribute their unused
    // quotas in round-robin passes rather than weakening clearance.
    for pass in 0..=SCATTER_SECTORS {
        let old_count = sites.len();
        for sector in 0..SCATTER_SECTORS {
            let quota = if pass == 0 {
                kind.extra / SCATTER_SECTORS + usize::from(sector < kind.extra % SCATTER_SECTORS)
            } else {
                1
            };
            let target = histogram[sector] + quota;
            while attempt[sector] < 1400 && histogram[sector] < target && sites.len() < kind.extra {
                let k = attempt[sector];
                attempt[sector] += 1;
                if let Some((site, bounds)) = open_scatter_site(
                    sector,
                    k,
                    kind,
                    floor,
                    sites.len(),
                    occupied,
                    swept,
                    centerline,
                ) {
                    sites.push(site);
                    boxes.push(bounds);
                    occupied.push(bounds);
                    histogram[sector] += 1;
                }
            }
        }
        if sites.len() == kind.extra {
            return Ok((sites, boxes, histogram));
        }
        if old_count == sites.len() {
            break;
        }
    }
    Err(format!(
        "only {} of {} requested scatter footprints clear all obstacles",
        sites.len(),
        kind.extra
    )
    .into())
}

/// Verify actual mesh vertices, grounding of each item, and that material
/// batching did not create a triangle joining two independent footprints.
fn verify_scatter(meshes: &[ProductMesh], sites: &[ScatterSite], kind: ScatterKind) -> R<()> {
    let mut order: Vec<_> = (0..sites.len()).collect();
    order.sort_by(|&a, &b| sites[a].0.total_cmp(&sites[b].0));
    let mut feet = vec![f64::INFINITY; sites.len()];
    let r = kind.radius + 1e-7;
    for m in meshes {
        let mut owners = Vec::with_capacity(m.mesh.positions.len());
        for p in &m.mesh.positions {
            if ![p.x, p.y, p.z].into_iter().all(f64::is_finite) {
                return Err("invalid scatter coordinate".into());
            }
            let start = order.partition_point(|&i| sites[i].0 < p.x - r);
            let within = order[start..]
                .iter()
                .copied()
                .take_while(|&i| sites[i].0 <= p.x + r)
                .find(|&i| (p.x - sites[i].0).hypot(p.y - sites[i].1) <= r)
                .ok_or("scatter geometry exceeds its XY footprint")?;
            let height = p.z - sites[within].2;
            if height < -1e-7 || height > kind.height + 0.20 {
                return Err("scatter geometry exceeds its vertical footprint".into());
            }
            feet[within] = feet[within].min(height);
            owners.push(within);
        }
        for t in &m.mesh.triangles {
            let [a, b, c] = t.map(|i| owners.get(i as usize).copied());
            if a.is_none() || a != b || a != c {
                return Err("scatter triangle spans distinct footprints".into());
            }
        }
    }
    if feet.iter().any(|z| *z > 0.30) {
        return Err("scatter item missing or unsupported".into());
    }
    Ok(())
}

const PIT_STORY_NAME: &str = "The dropped crate";

fn story_lighting(
    v: &Value,
    gallery: &Value,
    floor: f64,
    original: &Value,
    lens_power: f64,
) -> R<Value> {
    let station = |name| -> R<([f64; 3], f64)> {
        let row = gallery
            .as_array()
            .ok_or("missing story stations")?
            .iter()
            .find(|row| row["station"] == name)
            .ok_or("missing story light anchor")?;
        Ok((
            serde_json::from_value(row["origin_mm"].clone())?,
            row["scale"].as_f64().ok_or("missing story station scale")?,
        ))
    };
    let (pit, scale) = station(PIT_STORY_NAME)?;
    let (wood, _) = station("Hardwood works")?;
    let (works, _) = station("Industrial district")?;
    // The four rectangular slots are independent in this story shot; the
    // input Opus IV rig and the existing saved views are not rewritten.
    let lamp = |sign: f64| {
        json!({
            "center":[pit[0]+sign*42.*scale,pit[1]+22.*scale,pit[2]+62.*scale],
            "u":[6.5*scale,0.,0.],"v":[0.,-5.*scale,6.*scale],
            "radiance":[19.,15.,11.]
        })
    };
    let rects = [
        json!({"center":[wood[0]+30.,wood[1]-140.,floor+510.],"u":[270.,0.,0.],
               "v":[0.,-155.,88.],"radiance":[4.2,2.9,1.8]}),
        json!({"center":[works[0]+175.,works[1]-145.,floor+930.],"u":[370.,0.,0.],
               "v":[0.,-225.,100.],"radiance":[1.85,3.0,4.35]}),
        lamp(-1.),
        lamp(1.),
    ];
    let [x, y, z]: [f64; 3] = serde_json::from_value(v["optic_markers"][1]["center_mm"].clone())?;
    let lens = Vec3::new(x, y, z) + race_translation(v, floor);
    let lamp_origin = lens + Vec3::new(0., -153., 32.);
    let axis = (lens - lamp_origin)
        .normalized()
        .ok_or("invalid lens spotlight axis")?;
    let mut lights = original["punctual_lights"]
        .as_array()
        .cloned()
        .ok_or("missing inherited punctual lights")?;
    if lights.len() != 7 {
        return Err("story light rig expects seven inherited punctual lights".into());
    }
    lights.push(
        json!({"position_mm":[lamp_origin.x,lamp_origin.y,lamp_origin.z],
        "color":[0.69,0.82,1.],"intensity":lens_power,"reference_distance_mm":200.,
        "minimum_distance_mm":10.,"cone":{"emitted_axis":[axis.x,axis.y,axis.z],
            "inner_half_angle_radians":0.08,"outer_half_angle_radians":0.17}}),
    );
    let rig = json!({"area_lights":rects,"punctual_lights":lights,"environment":[0.33,0.35,0.40]});
    let _: JobOptions = serde_json::from_value(json!({"lighting":&rig}))?;
    Ok(rig)
}

fn story_spot_power(frame: usize, first: usize, last: usize) -> f64 {
    let center = (first as f64 + last as f64) * 0.5;
    let width = (last - first).max(1) as f64 * 0.21;
    let distance = (frame as f64 - center) / width;
    0.9 + 7.0 * (-0.5 * distance * distance).exp()
}

fn story_digest(bytes: &[u8]) -> String {
    solidcraft_engine::doc::render_resources::HdrId::of(bytes).to_string()
}

fn bind_story_plan(mut plan: Value, design: &[u8], timeline: &Value) -> R<Value> {
    plan["schema"] = "opus-v-story-v1".into();
    plan["design_sha256"] = story_digest(design).into();
    plan["vehicle_sha256"] = story_digest(&serde_json::to_vec(timeline)?).into();
    Ok(plan)
}

fn check_story_plan<'a>(plan: &'a Value, design: &[u8], timeline: &Value) -> R<&'a [Value]> {
    if plan["schema"] != "opus-v-story-v1"
        || plan["design_sha256"] != story_digest(design)
        || plan["vehicle_sha256"] != story_digest(&serde_json::to_vec(timeline)?)
    {
        return Err(
            "story camera plan does not match these exact design and vehicle inputs; recompose"
                .into(),
        );
    }
    let frames = timeline["frames"]
        .as_array()
        .ok_or("missing vehicle timeline")?;
    let ids: Vec<_> = frames
        .iter()
        .enumerate()
        .filter_map(|(i, f)| (f["phase"] == "optical_chicane").then_some(i))
        .collect();
    let path = plan["path"].as_array().ok_or("missing story camera path")?;
    if ids.len() < 3
        || path.len() != ids.len()
        || ids.windows(2).any(|p| p[1] != p[0] + 1)
        || plan["floor_mm"].as_f64().is_none()
    {
        return Err("invalid story camera path or ground plane".into());
    }
    let (a, b) = (ids[0], ids[ids.len() - 1]);
    for (row, i) in path.iter().zip(ids) {
        if row["frame"].as_u64() != Some(i as u64)
            || row["lens_spot_power"]
                .as_f64()
                .is_none_or(|x| (x - story_spot_power(i, a, b)).abs() > 1e-10)
        {
            return Err("story frame order or lens timing changed since compose".into());
        }
        let c: Camera = serde_json::from_value(row["camera"].clone())?;
        if c.distance <= 0.
            || ![c.eye().x, c.eye().y, c.eye().z]
                .into_iter()
                .all(f64::is_finite)
        {
            return Err("invalid story camera geometry".into());
        }
    }
    Ok(path)
}

#[cfg(test)]
mod story_tests {
    use super::*;
    #[test]
    fn exact_story_sources_and_complete_track_are_required() {
        let v = json!({"frames":[{"phase":"jump"},{"phase":"optical_chicane"},{"phase":"optical_chicane"},{"phase":"optical_chicane"}]});
        let path = (1..=3)
            .map(|i| {
                json!({"frame":i,"camera":Camera::default(),
                "lens_spot_power":story_spot_power(i,1,3)})
            })
            .collect::<Vec<_>>();
        let mut p = bind_story_plan(json!({"floor_mm":-47.,"path":path}), b"design", &v).unwrap();
        assert_eq!(check_story_plan(&p, b"design", &v).unwrap().len(), 3);
        assert!(check_story_plan(&p, b"another design", &v).is_err());
        assert!(check_story_plan(&p, b"design", &json!({"frames":[]})).is_err());
        p["path"][1]["lens_spot_power"] = 0.0.into();
        assert!(check_story_plan(&p, b"design", &v).is_err());
        p["path"][1]["lens_spot_power"] = story_spot_power(2, 1, 3).into();
        p["path"].as_array_mut().unwrap().remove(1);
        assert!(check_story_plan(&p, b"design", &v).is_err());
    }
}

/// Near-track placements are compact; outer stations are larger. Neither
/// class can occupy the sampled track corridor or another saved body.
fn perimeter_gallery(
    v: &Value, source: &Value, stages: &[(String,ProductScene)], floor: f64,phase:f64,
) -> R<PerimeterAssembly> {
    let source_rows=source["bodies"].as_array().ok_or("missing source bodies")?;
    let mut occupied: Vec<BoundsPair> = source_rows.iter().map(|b| {
        Ok::<_,serde_json::Error>((serde_json::from_value(b["bounds"]["min"].clone())?,
                                  serde_json::from_value(b["bounds"]["max"].clone())?))
    }).collect::<Result<_,_>>()?;
    let mesh_box=|p:&ProductMesh| {
        let b=p.mesh.bounds();
        ([b.min.x,b.min.y,b.min.z],[b.max.x,b.max.y,b.max.z])
    };
    for (name,stage) in stages {
        if name!="vehicle" && name!="backdrop" { occupied.extend(stage.meshes.iter().map(mesh_box)); }
    }
    let track=v["track"].as_array().ok_or("missing track centerline")?;
    let shift=race_translation(v,floor);
    let swept=swept_car_bounds(v,floor)?;
    let centerline=track.iter().map(|p| {
        let [x,y,z]:[f64;3]=serde_json::from_value(p["position_mm"].clone())?;
        Ok::<_,serde_json::Error>((x+shift.x,y+shift.y,z+shift.z))
    }).collect::<Result<Vec<_>,_>>()?;
    // The station scopes are deliberate front, flank and background
    // anchors. The bounded search prefers the authored point, then moves
    // nearby while preserving smooth scenic spacing.
    let plan = [
        ("walnut","Inner walnut showcase",[-415.,-397.],0.53,true),
        ("tires_low","Inner tire service", [308.,-399.],0.46,true),
        ("fdm_low","Inner printed marker",[453.,-356.],0.56,true),
        ("oak","Turned oak pavilion",[-700.,-720.],1.25,false),
        ("plastic","Polymer forms",[449.,-719.],1.21,false),
        ("tires","Rubber pit columns",[730.,-622.],0.92,false),
        ("fdm","Spiral print sculpture",[-967.,-471.],1.23,false),
        ("rocks","Earth and minerals",[1010.,-344.],1.15,false),
        ("stands","South miniature grandstand",[58.,-759.],0.97,false),
        ("stands","East miniature grandstand",[1026.,11.],1.12,false),
        ("lamps","Paddock light posts",[-330.,-671.],0.82,false),
        ("lamps","Promenade light posts",[664.,-747.],0.76,false),
        ("industry","Industrial district",[414.,1012.],2.65,false),
        ("wood_exhibit","Hardwood works",[-916.,524.],1.90,false),
        ("rock_faces","Geek relief cliff",[-1262.,1009.],1.59,false),
        ("pit","Open maintenance pit",[836.,-755.],1.10,false),
        ("audience","Robot fan club",[-275.,-756.],1.28,false),
        ("crane","Moving logistics gantry",[1543.,244.],1.69,false),
        ("sign","Paddock wayfinding",[-327.,-735.],0.65,false),
        ("sign","Industry service wayfinding",[677.,456.],0.77,false),
        ("forest","West printed woodland",[-1568.,-430.],1.46,false),
        ("forest","Cliff-side printed woodland",[-1933.,871.],1.37,false),
        ("forest","Northwest printed woodland",[-1060.,1468.],1.55,false),
        ("forest","East printed woodland",[1642.,525.],1.40,false),
        ("forest","Southeast printed woodland",[1445.,-516.],1.50,false),
        ("magi","Three Kings woodland clearing",[-1340.,-581.],1.26,false),
        ("wood_scraps","Discarded chicane shims",[-545.,-370.],0.46,true),
        ("wood_scraps","Loose inner pit blocks",[175.,-393.],0.48,true),
        ("wood_scraps","Fallen launch strip",[-563.,-590.],0.56,false),
        ("wood_scraps","Sawmill verge scraps",[-1027.,-610.],1.06,false),
        ("wood_scraps","Western warehouse offcuts",[-946.,235.],1.13,false),
        ("wood_scraps","Rough-sawn hardwood yard",[-662.,667.],1.38,false),
        ("wood_scraps","Broken pallet at relief approach",[-687.,849.],0.88,false),
        ("wood_scraps","Grandstand planks and shims",[80.,-960.],0.88,false),
        ("wood_scraps","Trackside cutoffs under the lamps",[472.,-864.],0.83,false),
        ("wood_scraps","Aggregate yard mixed scraps",[1120.,-530.],0.98,false),
        ("wood_scraps","Craneway broken packing",[1262.,282.],0.95,false),
        ("wood_scraps","Pipe district spillover",[1494.,839.],0.97,false),
        ("wood_scraps","Forest clearing abandoned boards",[-1444.,-745.],1.06,false),
        ("robot","Solo robot",[-80.,-702.],1.18,false),
        ("pit_story",PIT_STORY_NAME,[-306.,-565.],1.03,false),
    ];
    let mut meshes=Vec::new();
    let mut receipt=Vec::new();
    let mut pit_origin=None;
    for (kind,name,preferred,base_scale,inside) in plan {
        let raw=stations::perimeter_props_at(kind,&format!("Opus V | {name}"),phase)?;
        let (lo,hi)=bounds_from_points(raw.iter().flat_map(|b| b.mesh.positions.iter().copied()));
        let (lo,hi)=if kind=="crane" {
            (([-120.,-70.,-1.]),([120.,70.,178.]))
        } else {(lo,hi)};
        let mut selected=None;
        let width=if inside {20.} else {40.};
        let offsets=[(0.,0.),(1.,0.),(-1.,0.),(0.,1.),(0.,-1.),(2.,0.),(-2.,0.),
          (2.,1.),(-2.,1.),(2.,-1.),(-2.,-1.),(3.,0.),(-3.,0.),(0.,2.),(0.,-2.)];
        for scale in [base_scale,base_scale*0.82,base_scale*0.66] {
            for (dx,dy) in offsets {
                let x=preferred[0]+width*dx;
                let y=preferred[1]+width*dy;
                let base=[x,y,floor+0.20-lo[2]*scale];
                let bounds=(
                    std::array::from_fn(|i| base[i]+lo[i]*scale),
                    std::array::from_fn(|i| base[i]+hi[i]*scale));
                if occupied.iter().copied().any(|b|axis_gap(bounds,b)<8.) {continue;}
                let swept_gap=swept.iter().copied().map(|b|axis_gap(bounds,b))
                    .fold(f64::INFINITY,f64::min);
                if swept_gap < 8. { continue; }
                let road_gap=centerline.iter().map(|&(cx,cy,_)| {
                    let gx=(bounds.0[0]-cx).max(cx-bounds.1[0]).max(0.);
                    let gy=(bounds.0[1]-cy).max(cy-bounds.1[1]).max(0.);
                    gx.hypot(gy)
                }).fold(f64::INFINITY,f64::min);
                // 31 mm half width, plus sampling and safety guard. The
                // downstream full triangle and 344-pose checks still run.
                if road_gap < 49. { continue; }
                selected=Some((bounds,base,scale,road_gap,swept_gap));
                break;
            }
            if selected.is_some() { break; }
        }
        let Some((bounds,base,scale,gap,swept_gap))=selected else {
            return Err(format!("no clear display footprint for {name} in requested zone").into());
        };
        if kind=="pit_story" { pit_origin=Some((base,scale)); }
        let delta=Vec3::new(base[0],base[1],base[2]);
        for mut b in raw {
            for p in &mut std::sync::Arc::make_mut(&mut b.mesh).positions { *p=*p*scale+delta; }
            meshes.push(b);
        }
        occupied.push(bounds);
        receipt.push(json!({"station":name,"inside":inside,"center_mm":[base[0],base[1]],"origin_mm":base,
            "scale":scale,"sampled_centerline_gap_mm":gap,"sampled_swept_car_gap_mm":swept_gap}));
    }
    let (wood,mut scatter_bounds,woods_per_sector) = scatter_plan(WOOD_SCATTER,floor,&mut occupied,&swept,&centerline,pit_origin)?;
    let (trees,tree_bounds,trees_per_sector) = scatter_plan(TREE_SCATTER,floor,&mut occupied,&swept,&centerline,None)?;
    scatter_bounds.extend(tree_bounds);
    let (w,t) = stations::scatter_materials(&wood,&trees)?;
    verify_scatter(&w,&wood,WOOD_SCATTER)?;
    verify_scatter(&t,&trees,TREE_SCATTER)?;
    let triangles = |meshes: &[ProductMesh]| meshes.iter().map(|m| m.mesh.triangles.len()).sum::<usize>();
    let stats = json!({"sectors":woods_per_sector.len(),"wood":{"preserved":WOOD_SCATTER.preserved,"added":wood.len(),"total":WOOD_SCATTER.preserved+wood.len(),"pit_spill":wood.len()-woods_per_sector.iter().sum::<usize>(),"per_sector_added":woods_per_sector,"triangles_added":triangles(&w)},
        "fdm_trees":{"preserved":TREE_SCATTER.preserved,"added":trees.len(),"total":TREE_SCATTER.preserved+trees.len(),"per_sector_added":trees_per_sector,"triangles_added":triangles(&t)}});
    Ok(PerimeterAssembly {
        stations:vehicle::scene(meshes), batches:vehicle::scene(w.into_iter().chain(t).collect()),
        scatter_bounds, stations_audit:Value::Array(receipt), scatter_audit:stats,
    })
}

/// Conservative CAD-specific audit: original body AABBs and each station,
/// individual vehicle triangles and the union of adjacent pose envelopes.
/// The benchmark does not claim a continuous dynamics collision solver.
fn check_perimeter(
    v: &Value,
    input: &Value,
    additions: &[(String, ProductScene)],
    floor: f64,
    scatter_bounds: &[BoundsPair],
) -> R<Value> {
    if !ground_route(v) {
        return Ok(Value::Null);
    }
    let rows = input["bodies"]
        .as_array()
        .ok_or("missing obstacle bodies")?;
    let mut obstacles: Vec<BoundsPair> = rows
        .iter()
        .map(|body| {
            let lo = serde_json::from_value(body["bounds"]["min"].clone())?;
            let hi = serde_json::from_value(body["bounds"]["max"].clone())?;
            Ok::<_, serde_json::Error>((lo, hi))
        })
        .collect::<Result<_, _>>()?;
    for (label, m) in additions {
        if label == "vehicle" || label == "backdrop" || label == SCATTER_LABEL {
            continue;
        }
        for p in &m.meshes {
            let b = p.mesh.bounds();
            obstacles.push(([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]));
        }
    }
    obstacles.extend_from_slice(scatter_bounds);
    let measured_gap = |bounds| {
        obstacles
            .iter()
            .copied()
            .enumerate()
            .fold((f64::INFINITY, 0), |best, (index, b)| {
                let d = axis_gap(bounds, b);
                if d < best.0 { (d, index) } else { best }
            })
    };
    let race = additions
        .iter()
        .find(|(name, _)| name == "vehicle")
        .ok_or("missing vehicle stage")?;
    let mut static_clearance = f64::INFINITY;
    for m in &race.1.meshes {
        for t in &m.mesh.triangles {
            static_clearance = static_clearance
                .min(measured_gap(bounds_from_points(t.map(|i| m.mesh.positions[i as usize]))).0);
        }
    }
    let mut wheel_clearance = f64::INFINITY;
    let mut limiting = (0, 0);
    let swept = swept_car_bounds(v,floor)?;
    for (frame,&bounds) in swept.iter().enumerate() {
        let (gap, obstacle) = measured_gap(bounds);
        if gap < wheel_clearance {
            wheel_clearance = gap;
            limiting = (frame, obstacle);
        }
    }
    if static_clearance < 3. || wheel_clearance < 3. {
        return Err(format!("ground circuit clearance requires 3 mm: static {static_clearance:.3} mm; sampled car {wheel_clearance:.3} mm at {limiting:?}").into());
    }
    Ok(
        json!({"layout":"perimeter","static_aabb_gap_mm":static_clearance,"sampled_car_aabb_gap_mm":wheel_clearance,
        "source_bodies":rows.len(),"station_and_source_bounds":obstacles.len(),
        "car_intervals":swept.len(),"normal_road_above_floor_mm":21.}),
    )
}

/// Fit the enlarged visual inventory without treating the backdrop plane as
/// a subject. The 14% frame-space margin is conservative for body bounds,
/// not a claim that the foreground cannot occlude individual prop details.
fn fit_expanded_overview(scene:&ProductScene)->R<Camera> {
    let mut cam=Camera{ target:Vec3::new(-315.,235.,94.),yaw:-0.39,pitch:0.66,
                    distance:4090.,fov:0.61,..Default::default() };
    let (right,up,back)=cam.basis();
    let mut display=Vec::new();
    for b in &scene.meshes {
        if b.name.contains("Studio floor graphite")||b.name.contains("Studio floor slate") {continue;}
        let a=b.mesh.bounds();
        for j in 0..8 {
            display.push(Vec3::new(if j&1==0 {a.min.x}else{a.max.x},
                if j&2==0 {a.min.y}else{a.max.y},if j&4==0{a.min.z}else{a.max.z}));
        }
    }
    if display.is_empty() || display.iter().any(|p|![p.x,p.y,p.z].iter().all(|v|v.is_finite())) {
        return Err("cannot frame missing or non-finite gallery bounds".into());
    }
    let project_center = |a:Vec3| {
        let (lo,hi)=display.iter().map(|p|(*p-cam.target).dot(a))
            .fold((f64::INFINITY,f64::NEG_INFINITY),|(lo,hi),v|(lo.min(v),hi.max(v)));
        (lo+hi)*0.5
    };
    cam.target=cam.target+right*project_center(right)+up*project_center(up);
    let tangent=(cam.fov*0.5).tan();
    cam.distance=display.iter().map(|p| {
        let p=*p-cam.target;
        let x=p.dot(right).abs()/(tangent*(16./9.)*0.86);
        let y=p.dot(up).abs()/(tangent*0.86);
        p.dot(back)+x.max(y)
    }).fold(0.,f64::max).max(2900.);
    Ok(cam)
}

fn trackside_if_clear(scene:&ProductScene)->Option<Camera>{
    let car=scene.meshes.iter().find(|m|m.name.contains("Car enamel petrol green"))?;
    let b=car.mesh.bounds();
    let center=(b.min+b.max)*0.5;
    let roof=Vec3::new(center.x,center.y,b.max.z-0.3);
    let first=|eye:Vec3,target:Vec3| -> bool {
        let d=target-eye;
        let mut min=1.6;
        let mut car_first=false;
        for m in &scene.meshes {
            for abc in &m.mesh.triangles {
                let [a,b,c]=abc.map(|i|m.mesh.positions[i as usize]);
                let e=b-a; let f=c-a; let p=d.cross(f);
                let det=e.dot(p);
                if det.abs()<1e-12 { continue; }
                let t=eye-a; let u=t.dot(p)/det;
                if !(0. ..=1.).contains(&u) {continue;}
                let q=t.cross(e); let v=d.dot(q)/det;
                if v<0. || u+v>1. {continue;}
                let dist=f.dot(q)/det;
                if dist>1e-6 && dist<min {
                    min=dist;car_first=m.name.contains("Car ");
                }
            }
        }
        car_first
    };
    for off in [Vec3::new(175.,-200.,140.),Vec3::new(230.,-290.,178.),
                 Vec3::new(65.,-300.,155.),Vec3::new(125.,-360.,220.),
                 Vec3::new(375.,-315.,265.),Vec3::new(-245.,-360.,220.)] {
        let eye=center+off;
        let probes=[roof,roof+Vec3::new(5.,-4.,-1.),roof+Vec3::new(-5.,4.,-1.)];
        if probes.into_iter().filter(|p|first(eye,*p)).count()<2 {continue;}
        let target=center+Vec3::new(42.,18.,30.);
        let delta=eye-target; let distance=delta.len();
        let cam=Camera{target,distance,yaw:(-delta.x).atan2(-delta.y),
            pitch:(delta.z/distance).asin(),fov:0.68,..Default::default()};
        if (cam.eye()-eye).len()<=1e-8 {return Some(cam);}
    }
    None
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
    let [_, _, base_floor]: [f64; 3] =
        serde_json::from_value(source_scene["bounds"]["min"].clone())?;
    if !base_floor.is_finite() {
        return Err("benchmark source has no finite bottom bound".into());
    }
    // Keep the new stage floor below the actual preserved assembly; it
    // must not cover lower native parts or create a synthetic intersection.
    let floor_z = (-47.0_f64).min(base_floor - 2.0);
    let mut additions = style_groups(v, 0.35, floor_z)?;
    let mut gallery_audit=Value::Null;
    let mut scatter_audit=Value::Null;
    let mut scatter_bounds=Vec::new();
    if ground_route(v) {
        let gallery=perimeter_gallery(v,&source_scene,&additions,floor_z,0.35)?;
        additions.push(("perimeter gallery".into(),gallery.stations));
        additions.push((SCATTER_LABEL.into(),gallery.batches));
        gallery_audit=gallery.stations_audit;
        scatter_audit=gallery.scatter_audit;
        scatter_bounds=gallery.scatter_bounds;
    }
    let route_audit = check_perimeter(v, &source_scene, &additions, floor_z, &scatter_bounds)?;
    let mut extra_names = BTreeSet::new();
    let mut optical_new = BTreeMap::new();
    let mut coatings = BTreeMap::new();
    for (group, scene) in &additions {
        for b in &scene.meshes {
            assert!(extra_names.insert(b.name.clone()));
            let mut look = Look::custom(b.color, b.opacity);
            if let Some(s) = b.surface {
                look.pbr = Some(
                    PbrParameters::new(s.metallic(), s.roughness(), s.dielectric_ior())
                        .map_err(|e| format!("{e:?}"))?,
                );
                if let Some(c) = s.clear_coat() {
                    coatings.insert(
                        b.name.clone(),
                        json!({"weight":c.weight(),"roughness":c.roughness(),"ior":c.ior()}),
                    );
                }
            }
            if let Some(t) = b.transmission {
                let [r, g, q] = [t.extinction().x, t.extinction().y, t.extinction().z];
                let ior = b
                    .surface
                    .ok_or("optical material missing real IOR")?
                    .dielectric_ior();
                let mut value = json!({"ior":ior,"absorption_per_mm":[r,g,q],"boundary":"closed_mesh","thickness_mm":0.,
                         "shadow_transmission":t.shadow_transmission()});
                if let Some(model) = t.model() {
                    value["model"] = serde_json::to_value(model)?;
                }
                optical_new.insert(b.name.clone(), value);
            }
            assert!(
                new_doc
                    .appearances
                    .bodies
                    .insert(b.name.clone(), look)
                    .is_none()
            );
        }
        new_doc.add_feature(
            FeatureKind::MeshImport {
                file: "Opus V procedural additions".into(),
                meshes: scene.meshes.iter().map(mesh_data).collect(),
            },
            Some(&format!("Opus V | {group}")),
        )?;
    }
    assert_eq!(&new_doc.features[..old_features.len()], &old_features);
    assert!(without_new_looks(
        &old_looks,
        &serde_json::to_value(&new_doc.appearances)?,
        &extra_names
    )?);
    assert_eq!(old_render, serde_json::to_value(&new_doc.render)?);
    let mut derivative = Session::new(new_doc);
    let derived_scene = derivative.execute("render.scene", &json!({}))?;
    let new_rows = stable_rows(&derived_scene)?;
    assert!(rows.iter().all(|(id, row)| new_rows.get(id) == Some(row)));
    assert_eq!(new_rows.len(), rows.len() + extra_names.len());
    let mut setup = source_setup["setup"].clone();
    let mut trackside=None;
    let overview=if ground_route(v) {
        let visual=solidcraft_engine::product_scene::extract(&derivative)?;
        trackside=trackside_if_clear(&visual);
        if let Some(area)=setup["job"]["options"]["lighting"]["area_lights"].as_array_mut() {
            if area.len()==4 {
                // A broad neutral rim replaces the narrow cool strip only
                // in the derived shot; no authored Opus IV light is edited.
                area[3]=json!({"center":[115.,725.,615.],"u":[415.,0.,0.],
                              "v":[0.,-210.,185.],"radiance":[1.10,1.14,1.20]});
            }
        }
        if setup["job"]["options"]["lighting"].is_object(){
            setup["job"]["options"]["lighting"]["environment"]=json!([0.19,0.205,0.23]);
        }
        fit_expanded_overview(&visual)?
    } else { camera_overview(Vec3::new(-90.,22.,310.)) };
    setup["camera"] = serde_json::to_value(overview)?;
    setup["width"] = 3840.into();
    setup["height"] = 2160.into();
    setup["job"]["options"]["samples"] = 24.into();
    setup["job"]["options"]["linear_exr"] = true.into();
    for b in derived_scene["bodies"]
        .as_array()
        .ok_or("missing derivative inventory")?
    {
        let name = b["name"].as_str().ok_or("missing derivative body name")?;
        if let Some(optics) = optical_new.remove(name) {
            assert_ne!(b["stable_target"], Value::Null);
            setup["optics"]
                .as_array_mut()
                .ok_or("missing inherited optics")?
                .push(json!({
                "target":b["stable_target"],"optics":optics}));
        }
        if let Some(coat) = coatings.remove(name) {
            setup["coats"]
                .as_array_mut()
                .ok_or("missing inherited coatings")?
                .push(json!({
                "target":b["stable_target"],"coat":coat}));
        }
    }
    assert!(optical_new.is_empty() && coatings.is_empty());
    if let Some(cam)=trackside {
        let mut low=setup.clone();
        low["camera"]=serde_json::to_value(cam)?;
        derivative.execute("render.settings.set",&json!({"name":"Opus V Trackside","set":low}))?;
    }
    let mut story_plan = None;
    if ground_route(v) {
        let scene=solidcraft_engine::product_scene::extract(&derivative)?;
        let chase=gallery_chase::chase(v,race_translation(v,floor_z),floor_z,&scene)?;
        let (first,_) = chase.first().ok_or("missing chase camera path")?;
        let (last,_) = chase.last().ok_or("missing chase camera path end")?;
        let spot=|frame| story_spot_power(frame,*first,*last);
        let mut lit=setup.clone();
        let base=&setup["job"]["options"]["lighting"];
        lit["job"]["options"]["lighting"]=story_lighting(v,&gallery_audit,floor_z,base,spot((*first+*last)/2))?;
        let lens_spot=lit["job"]["options"]["lighting"]["punctual_lights"].as_array()
            .and_then(|a|a.last()).ok_or("missing authored lens spotlight")?.clone();
        derivative.execute("render.settings.set",&json!({"name":"Opus V Story","set":lit}))?;
        let mut low=lit.clone();
        low["camera"]=serde_json::to_value(chase[chase.len()/2].1)?;
        derivative.execute("render.settings.set",&json!({"name":"Opus V Chase","set":low}))?;
        let story_camera=|name:&str,d:f64,yaw:f64,offset:f64|->R<Camera> {
            let item=gallery_audit.as_array().ok_or("missing gallery")?.iter()
                .find(|row|row["station"]==name).ok_or("missing cutaway anchor")?;
            let [x,y,z]:[f64;3]=serde_json::from_value(item["origin_mm"].clone())?;
            Ok(Camera{target:Vec3::new(x+offset,y-15.,z+40.),distance:d,yaw,pitch:0.43,
                      fov:0.65,..Default::default()})
        };
        let pit=story_camera(PIT_STORY_NAME,295.,-0.30,10.)?;
        let guitar=story_camera("Solo robot",343.,0.22,-8.)?;
        let path=chase.iter().map(|(frame,cam)| json!({"frame":frame,"camera":cam,"lens_spot_power":spot(*frame)})).collect::<Vec<_>>();
        story_plan=Some(json!({
            "floor_mm":floor_z,"path":path,"cutaways":{"pit":pit,"guitarist":guitar},"lens_spot":lens_spot,
            "composition_note":"The recorded camera and spotlight match authored vehicle frame indices."
        }));
    }
    derivative.execute("render.settings.set", &json!({"name":"Opus V","set":setup}))?;
    let bytes = solidcraft_io::write_design_container(&derivative.doc)?;
    let mut reopen = Session::new(solidcraft_io::read_design(&bytes)?);
    let saved = reopen.execute("render.scene", &json!({}))?;
    assert_eq!(stable_rows(&saved)?, new_rows);
    assert_eq!(
        reopen.execute("render.settings.get", &json!({"name":"OPUS Master"}))?,
        source_setup
    );
    let artifact = out.join("Opus V.sc");
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&artifact)?
        .write_all(&bytes)?;
    if let Some(plan)=story_plan {
        fs::write(out.join("story-cameras.json"),serde_json::to_vec_pretty(&bind_story_plan(plan,&bytes,v)?)?)?;
    }
    assert_eq!(
        fs::read(input)?,
        original_bytes,
        "the original was not to be edited"
    );
    let host = wavefront::tiled_final_host()?;
    reopen.register_render_job_host(host)?;
    let input = json!({"setup":"Opus V","experimental_executor":"penumbra"});
    let attempted = match reopen.execute("render.preflight", &input) {
        Err(err) => {
            json!({"admitted":false,"actual_first_refusal":err.to_string(),"whole_render_started":false})
        }
        Ok(_) => {
            let j: JobId =
                serde_json::from_value(reopen.execute("render.start", &input)?["job"].clone())?;
            let status = reopen
                .render_job_handle(j)?
                .wait_timeout(Duration::from_secs(120))?;
            if status.progress.phase == Phase::Completed {
                reopen.execute(
                    "render.export",
                    &json!({"job":j,"format":"png","path":out.join("Opus V.png")}),
                )?;
                reopen.execute(
                    "render.export",
                    &json!({"job":j,"format":"exr","path":out.join("Opus V.exr")}),
                )?;
            }
            json!({"admitted":true,"whole_render_started":true,"status":format!("{:?}",status.progress.phase)})
        }
    };
    fs::write(
        out.join("whole-scene.json"),
        serde_json::to_vec_pretty(&json!({
            "name":"Opus V","base_bodies":rows.len(),"base_triangles":729874,"added_bodies":extra_names.len(),
            "total_triangles":body_count(&saved)?,"groups":additions.iter().map(|g|g.0.as_str()).collect::<Vec<_>>(),"original_unchanged":true,
            "original_saved_setup_unchanged":true,"phase":0.35,"road_clearance":route_audit,"gallery_placement":gallery_audit,"scatter":scatter_audit,"scenic_phase":0.35,"whole_scene_check":attempted
        }))?,
    )?;
    Ok(())
}
struct StoryInput {
    design: Vec<u8>,
    visual: ProductScene,
    plan: Value,
    trial: Value,
    lens_slot: usize,
}

fn load_story(v: &Value, input: &Path) -> R<StoryInput> {
    let source = fs::read(input)?;
    let mut saved = Session::new(solidcraft_io::read_design(&source)?);
    let visual = solidcraft_engine::product_scene::extract(&saved)?;
    let camera_path = input
        .parent()
        .ok_or("story design has no parent")?
        .join("story-cameras.json");
    let plan: Value = serde_json::from_slice(&fs::read(camera_path)?)?;
    let path = check_story_plan(&plan, &source, v)?;
    let floor = plan["floor_mm"]
        .as_f64()
        .ok_or("missing story ground plane")?;
    let canonical = gallery_chase::chase(v, race_translation(v, floor), floor, &visual)?;
    if canonical.len() != path.len() {
        return Err("chase geometry path length changed".into());
    }
    for (row, (index, c)) in path.iter().zip(canonical) {
        let saved: Camera = serde_json::from_value(row["camera"].clone())?;
        // Camera serialization can round by one ULP; compare visible pose.
        if row["frame"].as_u64() != Some(index as u64)
            || (saved.eye() - c.eye()).len() > 1e-8
            || (saved.target - c.target).len() > 1e-8
            || (saved.fov - c.fov).abs() > 1e-10
            || (saved.roll - c.roll).abs() > 1e-10
            || saved.up != c.up
        {
            return Err("saved chase camera differs from the geometry-checked pose".into());
        }
    }

    let trial =
        saved.execute("render.settings.get", &json!({"name":"Opus V Story"}))?["setup"].clone();
    let settings = trial["job"]["options"].clone();
    let lamps = settings["lighting"]["punctual_lights"]
        .as_array()
        .ok_or("missing story spotlights")?;
    let mut lens_slots = lamps
        .iter()
        .enumerate()
        .filter(|(_, l)| **l == plan["lens_spot"]);
    let (lens_slot, _) = lens_slots
        .next()
        .ok_or("saved story no longer contains its lens spotlight")?;
    if lens_slots.next().is_some() {
        return Err("ambiguous saved lens spotlight".into());
    }

    Ok(StoryInput {
        design: source,
        visual,
        plan,
        trial,
        lens_slot,
    })
}

fn verify_story(v: &Value, input: &Path, out: &Path) -> R<()> {
    let checked = load_story(v, input)?;
    let path = checked.plan["path"]
        .as_array()
        .ok_or("missing checked chase path")?;
    fs::write(
        out.join("story-input-check.json"),
        serde_json::to_vec_pretty(&json!({
            "design_sha256":checked.plan["design_sha256"],"vehicle_sha256":checked.plan["vehicle_sha256"],
            "camera_frames":path.len(),"verified_lens_slot":checked.lens_slot,
            "bodies":checked.visual.meshes.len(),"no_gpu_render":true
        }))?,
    )?;
    Ok(())
}

/// Render a small storyboard from the saved scene. An explicit diagnostic
/// mode uses opaque stand-ins and never writes a replacement project.
fn render_story(v: &Value, input: &Path, out: &Path, motion: bool) -> R<()> {
    let StoryInput {
        design: source,
        mut visual,
        plan,
        trial,
        lens_slot,
    } = load_story(v, input)?;
    let path = plan["path"]
        .as_array()
        .ok_or("missing checked story path")?;
    let floor = plan["floor_mm"]
        .as_f64()
        .ok_or("missing checked story floor")?;
    let mut settings = trial["job"]["options"].clone();
    let mut proxy_count = 0;
    for m in &mut visual.meshes {
        if m.transmission.take().is_some() || m.opacity != 1. {
            m.opacity = 1.;
            proxy_count += 1;
        }
        for f in &mut m.faces {
            f.transmission = None;
            f.opacity = 1.;
        }
    }
    settings
        .as_object_mut()
        .ok_or("missing story job")?
        .remove("aging");
    let mut opts: JobOptions = serde_json::from_value(settings.clone())?;
    opts.samples = 8;
    let host = wavefront::tiled_final_host()?;
    let mut request = req(serde_json::from_value(trial["camera"].clone())?, 1152, 648);
    request.background = serde_json::from_value(trial["background"].clone())?;
    let car_names = vehicle::story_car(
        v,
        path[0]["frame"].as_u64().ok_or("missing chase start")? as usize,
    )?;
    let is_race_car = |m: &ProductMesh| car_names.iter().any(|name| m.name.ends_with(&name.name));
    let car_count = visual.meshes.iter().filter(|m| is_race_car(m)).count();
    if car_count != car_names.len() {
        return Err(format!(
            "expected {} saved car parts, found {car_count}",
            car_names.len()
        )
        .into());
    }
    let mut cutaways = Vec::new();
    for (serial, name) in ["pit", "guitarist"]
        .into_iter()
        .enumerate()
        .filter(|_| !motion)
    {
        let camera = serde_json::from_value(plan["cutaways"][name].clone())?;
        let mut shot = req(camera, 1040, 650);
        shot.background = request.background;
        let result = export(
            &host,
            out,
            &format!("Opus V Story - {name} diagnostic"),
            980 + serial as u64,
            visual.clone(),
            shot,
            opts,
        );
        cutaways.push(
            json!({"name":name,"native":result.is_ok(),"issue":result.err().map(|e|e.to_string())}),
        );
    }
    let wide = (!motion).then(|| {
        export(
            &host,
            out,
            "Opus V Story - Wide diagnostic",
            992,
            visual.clone(),
            request,
            opts,
        )
    });
    visual.meshes.retain(|m| !is_race_car(m));
    let samples: Vec<_> = if motion {
        (0..path.len()).collect()
    } else {
        vec![path.len() / 5, path.len() / 2, 4 * path.len() / 5]
    };
    let mut outcomes = Vec::new();
    for (serial, j) in samples.into_iter().enumerate() {
        let row = &path[j];
        let attempt = (|| -> R<()> {
            let frame = row["frame"].as_u64().ok_or("missing chase frame")? as usize;
            let mut view = visual.clone();
            view.meshes.extend(
                vehicle::story_car(v, frame)?
                    .into_iter()
                    .map(|m| vehicle::translate(m, race_translation(v, floor))),
            );
            let (width, height) = if motion { (640, 360) } else { (960, 540) };
            let mut request = req(
                serde_json::from_value(row["camera"].clone())?,
                width,
                height,
            );
            request.background = serde_json::from_value(trial["background"].clone())?;
            let mut controls = settings.clone();
            let spots = controls["lighting"]["punctual_lights"]
                .as_array_mut()
                .ok_or("missing spot list")?;
            spots.get_mut(lens_slot).ok_or("missing lens spotlight")?["intensity"] =
                row["lens_spot_power"].clone();
            let mut options: JobOptions = serde_json::from_value(controls)?;
            options.samples = if motion { 2 } else { 6 };
            let identifier = if motion {
                format!("chase-{frame:03}")
            } else {
                format!("Opus V Story - Chase {frame:03} diagnostic")
            };
            export(
                &host,
                out,
                &identifier,
                993 + serial as u64,
                view,
                request,
                options,
            )
        })();
        outcomes.push(json!({"frame":row["frame"],"native":attempt.is_ok(),
            "issue":attempt.as_ref().err().map(|e|e.to_string())}));
    }
    fs::write(
        out.join("story-diagnostic.json"),
        serde_json::to_vec_pretty(&json!({
            "opaque_stand_ins":proxy_count,"aging_omitted":true,"caustics_qualified":false,"chase":outcomes,
            "cutaways":cutaways,"wide":wide.map(|wide|json!({"native":wide.is_ok(),"issue":wide.err().map(|e|e.to_string())}))
        }))?,
    )?;
    if source != fs::read(input)? {
        return Err("saved scene was modified by storyboard rendering".into());
    }
    if motion && outcomes.iter().any(|r| r["native"] != true) {
        return Err("one or more diagnostic motion frames did not complete".into());
    }
    Ok(())
}

fn main() -> R<()> {
    let a: Vec<_> = std::env::args_os().collect();
    if a.len()==4 && a[1]=="render-gallery" {
        let kind=a[2].to_str().ok_or("invalid gallery kind")?;
        let out=Path::new(&a[3]);
        fs::create_dir(out)?;
        return render_gallery_detail(kind,out);
    }
    if !(a.len() == 4 || a.len() == 5) {
        return Err("usage: penumbra_opus_v render VEHICLE_JSON NEW_DIR | compose VEHICLE_JSON NEW_DIR OPUS_IV.sc | render-story VEHICLE_JSON NEW_DIR OPUS_V.sc | render-chase VEHICLE_JSON NEW_DIR OPUS_V.sc | check-story VEHICLE_JSON NEW_DIR OPUS_V.sc | render-gallery KIND NEW_DIR".into());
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
    if a[1] == "check-story" && a.len() == 5 {
        return verify_story(&v,Path::new(&a[4]),output);
    }
    if (a[1] == "render-story" || a[1] == "render-chase") && a.len() == 5 {
        return render_story(&v,Path::new(&a[4]),output,a[1]=="render-chase");
    }
    Err("invalid Opus V command".into())
}
