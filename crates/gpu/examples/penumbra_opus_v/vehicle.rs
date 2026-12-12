//! Procedural miniature vehicle and rideable track for Opus V.
//! Native geometry, no brand assets. The telemetry is a separate deterministic
//! kinematic/ballistic benchmark, not a production vehicle dynamics solver.
use serde_json::{Value, json};
use solidcraft_geom::{Aabb3, Mesh, MeshGeom, Vec3Geom};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{ProductMesh, ProductScene, job::JobOptions};
use solidcraft_viewport::{
    Camera,
    surface::{OpaqueSurface, srgb8_to_linear},
};
use std::{error::Error, f64::consts::TAU, sync::Arc};
pub type R<T> = Result<T, Box<dyn Error>>;
pub type Stage = (ProductScene, Camera, JobOptions);

#[derive(Clone, Copy)]
struct Basis {
    x: Vec3,
    y: Vec3,
    z: Vec3,
}
fn vec(v: &Value) -> R<Vec3> {
    let [a, b, c]: [f64; 3] = serde_json::from_value(v.clone())?;
    if [a, b, c].iter().any(|q| !q.is_finite() || q.abs() > 10_000.) {
        return Err("invalid stage vector".into());
    }
    Ok(Vec3::new(a, b, c))
}
fn unit(v: Vec3) -> R<Vec3> {
    v.normalized().ok_or("zero-length stage frame".into())
}
fn basis(x: Vec3, z: Vec3) -> R<Basis> {
    let x = unit(x)?;
    let y = unit(z.cross(x))?;
    let real_z = unit(x.cross(y))?;
    if (real_z - z).len() > 0.002 {
        return Err("non-orthogonal vehicle frame".into());
    }
    Ok(Basis { x, y, z: real_z })
}
impl Basis {
    fn offset(self, origin: Vec3, x: f64, y: f64, z: f64) -> Vec3 {
        origin + self.x * x + self.y * y + self.z * z
    }
}

#[derive(Default)]
struct Part(Mesh);
impl Part {
    fn tri(&mut self, p: [Vec3; 3]) {
        if let Some(n) = (p[1] - p[0]).cross(p[2] - p[0]).normalized() {
            let i = self.0.positions.len() as u32;
            self.0.positions.extend(p);
            self.0.normals.extend([n; 3]);
            self.0.triangles.push([i, i + 1, i + 2]);
            self.0.tri_face.push(0);
        }
    }
    fn quad(&mut self, p: [Vec3; 4]) {
        self.tri([p[0], p[1], p[2]]);
        self.tri([p[0], p[2], p[3]]);
    }
    fn box_at(&mut self, p: Vec3, f: Basis, length: f64, width: f64, height: f64) {
        let t = [[-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.], [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.]]
            .map(|[a, b, c]| f.offset(p, a * length * 0.5, b * width * 0.5, c * height * 0.5));
        for face in [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]] {
            self.quad(face.map(|i| t[i]));
        }
    }
    fn beam(&mut self, a: Vec3, b: Vec3, r: f64, segments: usize) -> R<()> {
        let d = unit(b - a)?;
        let ref_axis = if d.z.abs() < 0.8 { Vec3::Z } else { Vec3::X };
        let u = unit(ref_axis.cross(d))?;
        let v = d.cross(u);
        let ring = |p: Vec3, i: usize| {
            let t = TAU * (i % segments) as f64 / segments as f64;
            p + (u * t.cos() + v * t.sin()) * r
        };
        for i in 0..segments {
            self.quad([ring(a, i), ring(a, i + 1), ring(b, i + 1), ring(b, i)]);
            self.tri([a, ring(a, i + 1), ring(a, i)]);
            self.tri([b, ring(b, i), ring(b, i + 1)]);
        }
        Ok(())
    }
    fn finish(self, name: &str, color: [u8; 3], roughness: f64, metal: f64) -> R<ProductMesh> {
        if self.0.triangles.is_empty() {
            return Err(format!("empty {name} geometry").into());
        }
        let [a, b, c] = color.map(srgb8_to_linear).map(f64::from);
        Ok(ProductMesh {
            name: format!("Opus V | {name}"),
            mesh: Arc::new(self.0),
            color,
            opacity: 1.,
            surface: Some(OpaqueSurface::new(Vec3::new(a, b, c), metal, roughness, 1.52)?),
            transmission: None,
            faces: Vec::new(),
        })
    }
}
pub fn scene(parts: Vec<ProductMesh>) -> ProductScene {
    let bounds = parts.iter().fold(Aabb3::EMPTY, |b, p| b.union(&p.mesh.bounds()));
    ProductScene { meshes: parts, bounds }
}
pub fn translate(mut p: ProductMesh, by: Vec3) -> ProductMesh {
    if by != Vec3::ZERO {
        for v in &mut Arc::make_mut(&mut p.mesh).positions {
            *v += by;
        }
    }
    p
}
pub fn checkerboard(cx: f64, cy: f64, z: f64, side: f64, nx: usize, ny: usize) -> R<Vec<ProductMesh>> {
    if !side.is_finite() || side <= 0. || nx == 0 || ny == 0 || nx > 64 || ny > 64 {
        return Err("invalid studio checkerboard size".into());
    }
    let mut dark = Part::default();
    let mut light = Part::default();
    let x0 = cx - side * nx as f64 * 0.5;
    let y0 = cy - side * ny as f64 * 0.5;
    for j in 0..ny {
        for i in 0..nx {
            let x = x0 + i as f64 * side;
            let y = y0 + j as f64 * side;
            let p = if (i + j) % 2 == 0 { &mut dark } else { &mut light };
            p.quad([Vec3::new(x, y, z), Vec3::new(x + side, y, z), Vec3::new(x + side, y + side, z), Vec3::new(x, y + side, z)]);
        }
    }
    Ok(vec![dark.finish("Studio floor graphite", [43, 47, 58], 0.88, 0.)?, light.finish("Studio floor slate", [87, 96, 112], 0.88, 0.)?])
}

#[derive(Clone, Copy)]
struct Road {
    p: Vec3,
    y: Vec3,
    z: Vec3,
    grounded: bool,
}
fn roadway(v: &Value) -> R<Vec<Road>> {
    let source = v["track"].as_array().ok_or("missing closed road")?;
    if v["closed"] != Value::Bool(true) || !(32..=1500).contains(&source.len()) {
        return Err("invalid bounded closed road".into());
    }
    let mut path = Vec::new();
    for q in source {
        let y = unit(vec(&q["lateral"])?)?;
        let z = unit(vec(&q["up"])?)?;
        if y.dot(z).abs() > 1e-4 {
            return Err("invalid road basis".into());
        }
        path.push(Road { p: vec(&q["position_mm"])?, y, z, grounded: q["on_track"].as_bool().ok_or("missing road or gap flag")? });
    }
    Ok(path)
}
fn at(p: Road, y: f64, z: f64) -> Vec3 {
    p.p + p.y * y + p.z * z
}
fn ribbon(m: &mut Part, a: Road, b: Road, y0: f64, y1: f64, z: f64) {
    m.quad([at(a, y0, z), at(b, y0, z), at(b, y1, z), at(a, y1, z)]);
}
/// For a forward segment, forward × up points towards negative lateral.
fn wall(m: &mut Part, a: Road, b: Road, y: f64, low: f64, high: f64, positive_lateral: bool) {
    let [p, q, r, s] = [at(a, y, low), at(b, y, low), at(b, y, high), at(a, y, high)];
    m.quad(if positive_lateral { [p, s, r, q] } else { [p, q, r, s] });
}
fn guard(m: &mut Part, a: Road, b: Road, sign: f64, width: f64) {
    let inside = sign * (width * 0.5 - 2.);
    let outside = sign * (width * 0.5 + 0.9);
    ribbon(m, a, b, inside.min(outside), inside.max(outside), 5.);
    wall(m, a, b, inside, -1.7, 5., sign < 0.);
    wall(m, a, b, outside, -1.7, 5., sign > 0.);
}
fn track_chunk(parts: &mut Vec<ProductMesh>, chunk: Option<usize>, bins: [&mut Part; 4]) -> R<()> {
    for (bin, (label, color, roughness, metallic)) in bins.into_iter().zip([
        ("Road blackened steel", [57, 64, 76], 0.44, 1.),
        ("Safety rails copper", [217, 104, 57], 0.34, 1.),
        ("Lane markers ivory", [222, 204, 158], 0.60, 0.),
        ("Rail support struts", [66, 92, 115], 0.42, 1.),
    ]) {
        let part = std::mem::take(bin);
        if part.0.triangles.is_empty() {
            continue;
        }
        let name = chunk.map_or_else(|| label.to_string(), |i| format!("{label} | interval {i:02}"));
        parts.push(part.finish(&name, color, roughness, metallic)?);
    }
    Ok(())
}

fn track(v: &Value, support_floor: Option<f64>) -> R<(Vec<ProductMesh>, Aabb3)> {
    let data = roadway(v)?;
    let width = v["track_width_mm"].as_f64().filter(|w| (45. ..=90.).contains(w)).ok_or("invalid track width")?;
    let mut road = Part::default();
    let mut rails = Part::default();
    let mut lines = Part::default();
    let mut truss = Part::default();
    let floor = support_floor.unwrap_or_else(|| data.iter().map(|p| p.p.z).fold(f64::INFINITY, f64::min) - 50.);
    // The exported body starts just above the physical stage so its
    // stanchions neither protrude through it nor become coincident.
    if !floor.is_finite() {
        return Err("invalid support floor".into());
    }
    let fixed = Basis { x: Vec3::X, y: Vec3::Y, z: Vec3::Z };
    let mut bounds = Aabb3::EMPTY;
    let mut parts = Vec::new();
    let split = support_floor.is_some();
    const CHUNK_POINTS: usize = 18;
    for i in 0..data.len() {
        if split && i != 0 && i % CHUNK_POINTS == 0 {
            track_chunk(&mut parts, Some(i / CHUNK_POINTS - 1), [&mut road, &mut rails, &mut lines, &mut truss])?;
        }
        let a = data[i];
        let b = data[(i + 1) % data.len()];
        if !(a.grounded && b.grounded) {
            continue;
        }
        let delta = b.p - a.p;
        if delta.len() < 1e-5 || delta.len() > 150. {
            continue;
        }
        let outer = width * 0.5;
        ribbon(&mut road, a, b, -outer, outer, 0.);
        ribbon(&mut road, b, a, -outer, outer, -3.);
        for s in [-1., 1.] {
            let y = outer * s;
            wall(&mut road, a, b, y, -3., 0., s > 0.);
            guard(&mut rails, a, b, s, width);
        }
        if i % 7 < 3 {
            ribbon(&mut lines, a, b, -1.1, 1.1, 0.10);
        }
        if i % 14 == 0 && a.z.z > 0.72 && a.p.z - floor > if support_floor.is_some() { 12. } else { 24. } {
            let top = at(a, 0., -3.);
            let foot = Vec3::new(top.x, top.y, floor);
            truss.beam(foot, top, 4., 7)?;
            let lateral = a.y * 12.;
            truss.beam(foot, top + lateral, 2., 5)?;
            truss.beam(foot, top - lateral, 2., 5)?;
            truss.box_at(foot + Vec3::Z * 1.6, fixed, 13., 18., 3.2);
        }
    }
    track_chunk(&mut parts, split.then_some((data.len() - 1) / CHUNK_POINTS), [&mut road, &mut rails, &mut lines, &mut truss])?;
    for p in &parts {
        bounds = bounds.union(&p.mesh.bounds());
    }
    Ok((parts, bounds))
}
fn shell_point(p: Vec3, f: Basis, x: f64, coord: [f64; 2]) -> Vec3 {
    f.offset(p, x, coord[0], coord[1])
}
fn shell(m: &mut Part, p: Vec3, f: Basis, stations: &[(f64, [[f64; 2]; 8])]) {
    for (i, pair) in stations.windows(2).enumerate() {
        let (a, profile_a) = pair[0];
        let (b, profile_b) = pair[1];
        for j in 0..8 {
            let k = (j + 1) % 8;
            m.quad([
                shell_point(p, f, a, profile_a[j]),
                shell_point(p, f, b, profile_b[j]),
                shell_point(p, f, b, profile_b[k]),
                shell_point(p, f, a, profile_a[k]),
            ]);
        }
        if i == 0 {
            for j in 1..7 {
                m.tri([0, j, j + 1].map(|x| shell_point(p, f, a, profile_a[x])));
            }
        }
        if i + 2 == stations.len() {
            for j in 1..7 {
                m.tri([0, j + 1, j].map(|x| shell_point(p, f, b, profile_b[x])));
            }
        }
    }
}
fn profile(w: f64, bottom: f64, top: f64) -> [[f64; 2]; 8] {
    // Keep a nonzero vertical side in thin sections. Scale both bevels by
    // the same amount, preserving their ratio and the authored thick shapes.
    let bevel = ((top - bottom) / 6.).min(1.);
    let side_bottom = bottom + 1.5 * bevel;
    let side_top = top - 3. * bevel;
    [[-w * 0.78, bottom], [-w, side_bottom], [-w, side_top], [-w * 0.8, top], [w * 0.8, top], [w, side_top], [w, side_bottom], [w * 0.78, bottom]]
}

const WHEEL_STATIONS: [(f64, f64); 4] = [(25., 22.), (25., -22.), (-25., 22.), (-25., -22.)];
const TREAD_HEIGHT: f64 = 0.1;

struct VehiclePose {
    origin: Vec3,
    frame: Basis,
    wheel_radius: f64,
    ride_height: f64,
    angle: f64,
    spring: [f64; 4],
}

impl VehiclePose {
    fn read(v: &Value, q: &Value) -> R<Self> {
        let wheel_radius = v["wheel_radius_mm"].as_f64().filter(|x| (6. ..=17.).contains(x)).ok_or("invalid wheel radius")?;
        let ride_height = v["ride_height_mm"].as_f64().filter(|x| (10. ..=25.).contains(x)).ok_or("invalid ride height")?;
        let origin = vec(&q["position_mm"])?;
        let frame = basis(vec(&q["forward"])?, vec(&q["up"])?)?;
        let angle = q["wheel_angle_rad"].as_f64().filter(|x| x.is_finite()).ok_or("invalid rolling angle")?;
        let spring: [f64; 4] = serde_json::from_value(q["suspension_mm"].clone())?;
        if spring.iter().any(|x| !x.is_finite() || x.abs() > 12.) {
            return Err("invalid suspension travel".into());
        }
        Ok(Self { origin, frame, wheel_radius, ride_height, angle, spring })
    }

    fn axle_height(&self, corner: usize) -> f64 {
        -self.ride_height + self.wheel_radius + self.spring[corner]
    }

    fn audit_half_extents(&self) -> (f64, f64, f64) {
        let tread_radius = self.wheel_radius + TREAD_HEIGHT;
        let mut forward = 46.0_f64;
        let mut low = -22.0_f64;
        let mut high = 27.0_f64;
        for (corner, (x, _)) in WHEEL_STATIONS.iter().enumerate() {
            let axle = self.axle_height(corner);
            forward = forward.max(x.abs() + tread_radius);
            low = low.min(axle - tread_radius);
            high = high.max(axle + tread_radius);
        }
        // The ±30 lateral margin covers ±22 axle centres and the 5.4 mm
        // shoulder. The springs and rims stay inside the body/wheel bounds.
        (forward, low, high)
    }

    fn audit_local_corner(&self, i: usize) -> (f64, f64, f64) {
        let (forward, low, high) = self.audit_half_extents();
        (if i & 1 != 0 { forward } else { -forward }, if i & 2 != 0 { 30. } else { -30. }, if i & 4 != 0 { high } else { low })
    }
}

pub fn audit_pose_corners(v: &Value, q: &Value) -> R<[Vec3; 8]> {
    let pose = VehiclePose::read(v, q)?;
    Ok(std::array::from_fn(|i| {
        let (x, y, z) = pose.audit_local_corner(i);
        pose.frame.offset(pose.origin, x, y, z)
    }))
}
fn wheel(tire: &mut Part, rim: &mut Part, tread: &mut Part, p: Vec3, f: Basis, a: f64, r: f64, side: f64) -> R<()> {
    let ring = |s: f64, rad: f64, k: usize, n: usize| {
        // Telemetry accumulates forward distance/radius. In this X/Z ring
        // convention a positive ring phase moves the contact patch forward.
        let angle = TAU * (k % n) as f64 / n as f64 - a;
        f.offset(p, rad * angle.cos(), s, rad * angle.sin())
    };
    let section = [(-5., r * 0.74), (-5.4, r * 0.91), (-4.2, r), (4.2, r), (5.4, r * 0.91), (5., r * 0.74)];
    for j in 0..section.len() {
        let (s0, r0) = section[j];
        let (s1, r1) = section[(j + 1) % section.len()];
        for k in 0..32 {
            tire.quad([ring(s0, r0, k, 32), ring(s1, r1, k, 32), ring(s1, r1, k + 1, 32), ring(s0, r0, k + 1, 32)]);
        }
    }
    let hub = f.offset(p, 0., side * 5.25, 0.);
    rim.beam(p, hub, r * 0.29, 12)?;
    for k in 0..6 {
        rim.beam(hub, ring(side * 5.05, r * 0.78, k, 6), 0.65, 5)?;
    }
    for k in (0..32).step_by(2) {
        let tip = r + TREAD_HEIGHT;
        tread.quad([ring(-4.5, tip, k, 32), ring(4.5, tip, k, 32), ring(4.5, tip, k + 1, 32), ring(-4.5, tip, k + 1, 32)]);
    }
    Ok(())
}
fn car(v: &Value, index: usize) -> R<(Vec<ProductMesh>, Vec3, Basis)> {
    let frames = v["frames"].as_array().ok_or("missing car timeline")?;
    if frames.len() < 2 || frames.len() > 4096 || index >= frames.len() {
        return Err("invalid car frame number".into());
    }
    let pose = VehiclePose::read(v, &frames[index])?;
    let VehiclePose { origin: p, frame: f, wheel_radius: radius, angle: a, .. } = pose;
    let mut chassis = Part::default();
    let mut shell_mesh = Part::default();
    let mut window = Part::default();
    let mut tire = Part::default();
    let mut rim = Part::default();
    let mut tread = Part::default();
    let mut springs = Part::default();
    let mut decals = Part::default();
    let mut lamps = Part::default();
    chassis.box_at(f.offset(p, 0., 0., -0.8), f, 69., 32., 4.);
    shell(
        &mut shell_mesh,
        p,
        f,
        &[
            (-40., profile(14., 0., 11.)),
            (-34., profile(19., -0.5, 15.)),
            (-16., profile(21., -0.5, 14.)),
            (14., profile(21., 0., 12.)),
            (32., profile(19., 0., 10.)),
            (42., profile(14., 1., 8.5)),
        ],
    );
    shell(
        &mut window,
        p,
        f,
        &[(-24., profile(16., 13., 15.)), (-12., profile(14., 12.5, 24.)), (3., profile(13., 12., 23.)), (16., profile(15., 10.5, 11.8))],
    );
    shell_mesh.box_at(f.offset(p, -5., 0., 23.2), f, 12., 22., 1.8);
    shell_mesh.box_at(f.offset(p, -33., 0., 20.), f, 7., 41., 1.9);
    for side in [-1., 1.] {
        shell_mesh.box_at(f.offset(p, -31., side * 12., 17.4), f, 2., 2., 4.7);
        decals.box_at(f.offset(p, 20., side * 3.4, 11.45), f, 12., 1.3, 0.6);
        lamps.box_at(f.offset(p, 41., side * 9., 7.), f, 2.4, 7., 1.4);
    }
    for (i, (x, y)) in WHEEL_STATIONS.into_iter().enumerate() {
        let axle = pose.axle_height(i);
        let p_wheel = f.offset(p, x, y, axle);
        wheel(&mut tire, &mut rim, &mut tread, p_wheel, f, a, radius, y.signum())?;
        let upper = f.offset(p, x, y * 0.67, 5.25);
        let lower = f.offset(p, x, y * 0.84, axle + 1.0);
        springs.beam(upper, lower, 1.0, 7)?;
        let d = unit(upper - lower)?;
        let u = unit(f.x.cross(d))?;
        let w = d.cross(u);
        for k in 0..22 {
            let point = |i: usize| {
                let v = i as f64 / 22.;
                let angle = TAU * 3.2 * v;
                lower + (upper - lower) * v + (u * angle.cos() + w * angle.sin()) * 1.9
            };
            springs.beam(point(k), point(k + 1), 0.35, 5)?;
        }
    }
    Ok((
        vec![
            chassis.finish("Car undertray", [52, 59, 68], 0.41, 1.)?,
            shell_mesh.finish("Car enamel petrol green", [34, 171, 139], 0.24, 0.)?,
            window.finish("Car dark cabin glazing proxy", [28, 47, 64], 0.14, 0.)?,
            tire.finish("Car matte rubber", [21, 24, 30], 0.83, 0.)?,
            rim.finish("Car machined wheels", [178, 202, 223], 0.26, 1.)?,
            tread.finish("Car moulded tread ribs", [15, 18, 22], 0.92, 0.)?,
            springs.finish("Car four-corner dampers", [219, 142, 76], 0.36, 1.)?,
            decals.finish("Car stripes", [234, 248, 200], 0.32, 0.)?,
            lamps.finish("Car headlamp housings", [228, 236, 227], 0.16, 1.)?,
        ],
        p,
        f,
    ))
}
pub fn station(v: &Value, index: usize, overview: bool, backdrop: bool) -> R<Stage> {
    station_on_floor(v, index, overview, backdrop, None)
}

pub fn station_on_floor(v: &Value, index: usize, overview: bool, backdrop: bool, floor: Option<f64>) -> R<Stage> {
    let (mut parts, bounds) = track(v, floor)?;
    let (car, p, f) = car(v, index)?;
    parts.extend(car);
    let center = (bounds.min + bounds.max) * 0.5;
    // Matte graphite/slate, beneath all modules, not a generated image backplate.
    if backdrop {
        parts.extend(checkerboard(center.x, center.y, bounds.min.z - 0.1, 90., 28, 18)?);
    }
    let look = if overview { center + Vec3::Z * 22. } else { p + f.x * 18. };
    let camera = Camera {
        target: look,
        yaw: if overview { -0.33 } else { -0.58 },
        pitch: if overview { 0.70 } else { 0.34 },
        distance: if overview { 2490. } else { 255. },
        fov: if overview { 0.44 } else { 0.46 },
        ..Default::default()
    };
    let light_base = if overview { center } else { p };
    let [x, y, z] = [light_base.x, light_base.y, light_base.z];
    let opts = serde_json::from_value(json!({"samples":16,"max_depth":8,"seed":2036,"linear_exr":true,"tone_map":"aces_fitted",
    "lighting":{"environment":[0.46,0.52,0.65],"area_lights":[
        {"center":[x-145.,y-115.,z+280.],"u":[150.,0.,0.],"v":[0.,-85.,0.],"radiance":[5.0,4.6,4.0]},
        {"center":[x+125.,y+170.,z+170.],"u":[108.,0.,0.],"v":[0.,-82.,0.],"radiance":[2.3,3.8,5.1]}
    ]}}))?;
    Ok((scene(parts), camera, opts))
}

#[cfg(test)]
mod orientation_tests {
    use super::*;

    fn assert_normals(part: &Part, quads: &[(usize, Vec3)]) {
        for &(first_vertex, dir) in quads {
            assert!(part.0.normals[first_vertex..first_vertex + 6].iter().all(|n| n.dot(dir) > 0.999_999));
        }
    }

    #[test]
    fn road_and_rail_winding_remains_outward_on_both_banked_sides() {
        let y = Vec3::new(0., 0.8, 0.6);
        let z = Vec3::new(0., -0.6, 0.8);
        let a = Road { p: Vec3::ZERO, y, z, grounded: true };
        let b = Road { p: Vec3::X * 12., ..a };
        for sign in [-1., 1.] {
            let mut road = Part::default();
            wall(&mut road, a, b, sign * 31., -3., 0., sign > 0.);
            assert_normals(&road, &[(0, y * sign)]);
            let mut rail = Part::default();
            guard(&mut rail, a, b, sign, 62.);
            assert_normals(&rail, &[(0, z), (6, -y * sign), (12, y * sign)]);
        }
    }

    #[test]
    fn shell_end_caps_face_outward() {
        let mut mesh = Part::default();
        let f = Basis { x: Vec3::X, y: Vec3::Y, z: Vec3::Z };
        let shape = profile(10., -4., 6.);
        shell(&mut mesh, Vec3::ZERO, f, &[(-3., shape), (3., shape)]);
        assert_eq!(mesh.0.triangles.len(), 28);
        assert!(mesh.0.normals[48..66].iter().all(|n| n.dot(-Vec3::X) > 0.999_999));
        assert!(mesh.0.normals[66..84].iter().all(|n| n.dot(Vec3::X) > 0.999_999));
    }

    #[test]
    fn forward_rolling_moves_bottom_tread_backwards_relative_to_axle() {
        let f = Basis { x: Vec3::X, y: Vec3::Y, z: Vec3::Z };
        let point = |a| {
            let (mut tire, mut rim, mut tread) = (Part::default(), Part::default(), Part::default());
            wheel(&mut tire, &mut rim, &mut tread, Vec3::ZERO, f, a, 12., 1.).unwrap();
            // Sample k=24 (bottom) starts quad 12, six emitted vertices per quad.
            tread.0.positions[72]
        };
        let start = point(0.);
        let delta = point(0.01) - start;
        assert!(start.z < -12. && start.x.abs() < 1e-9);
        assert!(delta.x < -0.12 && delta.z > 0.);
    }

    #[test]
    fn thin_glazing_profiles_keep_convex_caps_and_ordered_side_edges() {
        for profile in [profile(16., 13., 15.), profile(15., 10.5, 11.8)] {
            assert!(profile[1][1] < profile[2][1] && profile[6][1] < profile[5][1]);
            for i in 0..8 {
                let [a, b, c] = [profile[i], profile[(i + 1) % 8], profile[(i + 2) % 8]];
                let turn = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
                assert!(turn < 0., "{profile:?}");
            }
        }
    }

    #[test]
    fn audit_contains_emitted_mesh_at_admitted_extreme_suspension() -> R<()> {
        for ride in [10., 25.] {
            for radius in [6., 17.] {
                let frame = json!({
                    "position_mm": [20.,1.,7.], "forward": [1.,0.,0.], "up": [0.,-0.6,0.8],
                    "wheel_angle_rad": 0.7, "suspension_mm": [-12.,12.,3.,-4.]
                });
                let config = json!({"frames":[frame.clone(),frame.clone()],"wheel_radius_mm":radius,"ride_height_mm":ride});
                let (parts, p, f) = car(&config, 0)?;
                let corners = audit_pose_corners(&config, &frame)?;
                let (low, high) = ((corners[0] - p).dot(f.z), (corners[4] - p).dot(f.z));
                assert!(low <= -ride - 12. - TREAD_HEIGHT + 1e-9);
                let max_x = (corners[1] - p).dot(f.x);
                let max_y = (corners[2] - p).dot(f.y);
                for part in parts {
                    for vertex in &part.mesh.positions {
                        let d = *vertex - p;
                        let z = d.dot(f.z);
                        assert!(d.dot(f.x).abs() <= max_x + 1e-9 && d.dot(f.y).abs() <= max_y + 1e-9, "{}", part.name);
                        assert!(z >= low - 1e-9 && z <= high + 1e-9, "{} at {z}, [{low}, {high}]", part.name);
                    }
                }
            }
        }
        Ok(())
    }
}
