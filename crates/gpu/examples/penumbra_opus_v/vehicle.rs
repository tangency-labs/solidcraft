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
    if [a, b, c]
        .iter()
        .any(|q| !q.is_finite() || q.abs() > 10_000.)
    {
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
    // Reverse each triangle in place: keep the original diagonal and facet order.
    fn quad_reversed(&mut self, p: [Vec3; 4]) {
        self.tri([p[0], p[2], p[1]]);
        self.tri([p[0], p[3], p[2]]);
    }
    fn box_at(&mut self, p: Vec3, f: Basis, length: f64, width: f64, height: f64) {
        let t = [
            [-1., -1., -1.],
            [1., -1., -1.],
            [1., 1., -1.],
            [-1., 1., -1.],
            [-1., -1., 1.],
            [1., -1., 1.],
            [1., 1., 1.],
            [-1., 1., 1.],
        ]
        .map(|[a, b, c]| f.offset(p, a * length * 0.5, b * width * 0.5, c * height * 0.5));
        for face in [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ] {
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
            surface: Some(OpaqueSurface::new(
                Vec3::new(a, b, c),
                metal,
                roughness,
                1.52,
            )?),
            transmission: None,
            faces: Vec::new(),
        })
    }
}
pub fn scene(parts: Vec<ProductMesh>) -> ProductScene {
    let bounds = parts
        .iter()
        .fold(Aabb3::EMPTY, |b, p| b.union(&p.mesh.bounds()));
    ProductScene {
        meshes: parts,
        bounds,
    }
}
pub fn translate(mut p: ProductMesh, by: Vec3) -> ProductMesh {
    if by != Vec3::ZERO {
        for v in &mut Arc::make_mut(&mut p.mesh).positions {
            *v += by;
        }
    }
    p
}
pub fn checkerboard(
    cx: f64,
    cy: f64,
    z: f64,
    side: f64,
    nx: usize,
    ny: usize,
) -> R<Vec<ProductMesh>> {
    checkerboard_color(cx, cy, z, side, nx, ny, [[43, 47, 58], [87, 96, 112]], 0.88)
}

pub(super) fn graphite_sweep(cx: f64, cy: f64, z: f64) -> R<Vec<ProductMesh>> {
    checkerboard_color(cx, cy, z, 110., 64, 64, [[46, 50, 59], [63, 69, 81]], 0.95)
}

fn checkerboard_color(
    cx: f64,
    cy: f64,
    z: f64,
    side: f64,
    nx: usize,
    ny: usize,
    colors: [[u8; 3]; 2],
    roughness: f64,
) -> R<Vec<ProductMesh>> {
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
            let p = if (i + j) % 2 == 0 {
                &mut dark
            } else {
                &mut light
            };
            p.quad([
                Vec3::new(x, y, z),
                Vec3::new(x + side, y, z),
                Vec3::new(x + side, y + side, z),
                Vec3::new(x, y + side, z),
            ]);
        }
    }
    Ok(vec![
        dark.finish("Studio floor graphite", colors[0], roughness, 0.)?,
        light.finish("Studio floor slate", colors[1], roughness, 0.)?,
    ])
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
        path.push(Road {
            p: vec(&q["position_mm"])?,
            y,
            z,
            grounded: q["on_track"].as_bool().ok_or("missing road or gap flag")?,
        });
    }
    Ok(path)
}
fn at(p: Road, y: f64, z: f64) -> Vec3 {
    p.p + p.y * y + p.z * z
}
fn ribbon(m: &mut Part, a: Road, b: Road, y0: f64, y1: f64, z: f64) {
    m.quad([at(a, y0, z), at(b, y0, z), at(b, y1, z), at(a, y1, z)]);
}
// The road top is triangulated on its (0,0) to (1,1) diagonal.
// Clip the rubber footprint to those same faces instead of elevating a
// straight quad above the bank. This stays flush on twisted road sections.
const RUBBER_SURFACE_OFFSET: f64 = 0.21;
fn skid_patch(dst: &mut Part, a: Road, b: Road, outer: f64, poly: [[f64; 2]; 4]) {
    let v00 = at(a, -outer, 0.);
    let v10 = at(b, -outer, 0.);
    let v11 = at(b, outer, 0.);
    let v01 = at(a, outer, 0.);
    for sign in [1., -1.] {
        let side = |[u, w]: [f64; 2]| sign * (u - w);
        let mut clipped = Vec::with_capacity(5);
        for (start, end) in poly.into_iter().zip(poly.into_iter().cycle().skip(1)) {
            let (d0, d1) = (side(start), side(end));
            if d0 >= 0. {
                clipped.push(start);
            }
            if (d0 < 0. && d1 > 0.) || (d0 > 0. && d1 < 0.) {
                let t = d0 / (d0 - d1);
                let r = start[0] + (end[0] - start[0]) * t;
                clipped.push([r, r]);
            }
        }
        let world = |[u, w]: [f64; 2]| {
            let top = if sign > 0. {
                v00 * (1. - u) + v10 * (u - w) + v11 * w
            } else {
                v00 * (1. - w) + v11 * u + v01 * (w - u)
            };
            top + (a.z * (1. - u) + b.z * u) * RUBBER_SURFACE_OFFSET
        };
        for j in 1..clipped.len().saturating_sub(1) {
            dst.tri([world(clipped[0]), world(clipped[j]), world(clipped[j + 1])]);
        }
    }
}

fn rubber_deposits(
    source: &[Value],
    data: &[Road],
    outer: f64,
    drying: f64,
) -> R<Vec<ProductMesh>> {
    // Relative positions within an authored phase, not fixed point indices.
    let mut rich = Part::default();
    let mut worn = Part::default();
    let mut first = 0;
    while first < data.len() {
        let phase = source[first]["phase"].as_str().unwrap_or("");
        let end = first
            + source[first..]
                .iter()
                .take_while(|p| p["phase"].as_str().unwrap_or("") == phase)
                .count();
        let windows: &[(f64, f64)] = match phase {
            "optical_chicane" => &[(0.20, 0.47), (0.54, 0.82)],
            "sunset_banked_turn" => &[(0.32, 0.60)],
            "midnight_banked_turn" => &[(0.51, 0.80)],
            _ => &[],
        };
        let count = end - first;
        for &(from, to) in windows {
            let shape = |q: f64, sign: f64| {
                let q = q.clamp(0., 1.);
                let drift = (q - 0.5) * 4.0 + (q * std::f64::consts::PI).sin() * 2.4;
                // The toy car's wheel contact planes are +/-22 mm on the
                // nominal 62 mm road. Each trace drifts gently from that.
                let y = outer * (sign * 22. + drift) / 31.;
                let half_width = 0.48 + 1.65 * (q * std::f64::consts::PI).sin();
                let uv = |lateral| 0.5 + lateral / (2. * outer);
                [uv(y - half_width), uv(y + half_width)]
            };
            for i in first..end.saturating_sub(1) {
                let (a, b) = (data[i], data[i + 1]);
                if !a.grounded
                    || !b.grounded
                    || a.z.z < 0.72
                    || b.z.z < 0.72
                    || !(1e-5..=150.).contains(&(b.p - a.p).len())
                {
                    continue;
                }
                let base = i - first;
                let start = (count as f64 * from - base as f64).max(0.);
                let stop = (count as f64 * to - base as f64).min(1.);
                if stop - start < 0.12 {
                    continue;
                }
                let q = |u| ((base as f64 + u) / count as f64 - from) / (to - from);
                for (j, sign) in [-1., 1.].into_iter().enumerate() {
                    let pause = (base + j * 3) % 7;
                    // Independent gaps and frayed ends in the two trails.
                    let u0 = if pause == 2 { start.max(0.42) } else { start };
                    let u1 = if pause == 5 { stop.min(0.56) } else { stop };
                    if u1 - u0 < 0.10 {
                        continue;
                    }
                    let (l, r) = (shape(q(u0), sign), shape(q(u1), sign));
                    let dst = if pause == 3 || !(0.14..=0.86).contains(&q((u0 + u1) * 0.5)) {
                        &mut worn
                    } else {
                        &mut rich
                    };
                    skid_patch(
                        dst,
                        a,
                        b,
                        outer,
                        [[u0, l[0]], [u1, r[0]], [u1, r[1]], [u0, l[1]]],
                    );
                }
            }
        }
        first = end;
    }
    [
        (rich, "Road rubber deposits fresh", [29, 27, 28], 0.69),
        (worn, "Road rubber deposits worn", [45, 40, 40], 0.81),
    ]
    .into_iter()
    .filter(|(p, ..)| !p.0.triangles.is_empty())
    .map(|(p, name, color, roughness)| p.finish(name, color, roughness + 0.03 * drying, 0.))
    .collect()
}

fn road_panel(road: &mut Part, a: Road, b: Road, outer: f64) {
    ribbon(road, a, b, -outer, outer, 0.);
    ribbon(road, b, a, -outer, outer, -3.);
    // The top runs in opposite directions along its two longitudinal edges.
    let wall = |y| [at(a, y, 0.), at(b, y, 0.), at(b, y, -3.), at(a, y, -3.)];
    road.quad_reversed(wall(-outer));
    road.quad(wall(outer));
}
fn guard(m: &mut Part, a: Road, b: Road, sign: f64, width: f64) {
    let inside = sign * (width * 0.5 - 2.);
    let outside = sign * (width * 0.5 + 0.9);
    let top = [
        at(a, inside, 5.),
        at(b, inside, 5.),
        at(b, outside, 5.),
        at(a, outside, 5.),
    ];
    if sign < 0. {
        m.quad_reversed(top);
    } else {
        m.quad(top);
    }
    let wall = |y| [at(a, y, -1.7), at(b, y, -1.7), at(b, y, 5.), at(a, y, 5.)];
    if sign < 0. {
        m.quad_reversed(wall(inside));
        m.quad(wall(outside));
    } else {
        m.quad(wall(inside));
        m.quad_reversed(wall(outside));
    }
}
/// Optical wet-look preset over dry asphalt. The phase changes appearance,
/// not road geometry, tire contact, or physical water simulation.
pub(super) fn wet_fraction(chunk: usize, drying: f64) -> f64 {
    let base = [0.90, 1., 0.88, 0.68, 0.40, 0.18]
        .get(chunk)
        .copied()
        .unwrap_or(0.);
    base * (1. - drying.clamp(0., 1.))
}
fn track_chunk(
    parts: &mut Vec<ProductMesh>,
    chunk: Option<usize>,
    bins: [&mut Part; 4],
    drying: f64,
) -> R<()> {
    for (i, (bin, (label, color, roughness, metallic))) in bins
        .into_iter()
        .zip([
            ("Road blackened steel", [57, 64, 76], 0.44, 1.),
            ("Safety rails copper", [217, 104, 57], 0.34, 1.),
            ("Lane markers ivory", [222, 204, 158], 0.60, 0.),
            ("Rail support struts", [66, 92, 115], 0.42, 1.),
        ])
        .enumerate()
    {
        let part = std::mem::take(bin);
        if part.0.triangles.is_empty() {
            continue;
        }
        if let Some(k) = chunk.filter(|_| i == 0) {
            let wet = wet_fraction(k, drying);
            let tint = |dry: f64, damp: f64| (dry + (damp - dry) * wet).round() as u8;
            let name = format!("Road asphalt | interval {k:02}");
            let mut road = part.finish(
                &name,
                [tint(67., 36.), tint(72., 41.), tint(81., 51.)],
                0.81 - 0.25 * wet,
                0.,
            )?;
            if wet > 0. {
                let gloss = solidcraft_viewport::clear_coat::ClearCoat::new(
                    0.82 * wet,
                    0.26 - 0.145 * wet,
                    1.333,
                )?;
                road.surface = road.surface.map(|s| s.with_clear_coat(gloss));
            }
            parts.push(road);
        } else {
            let name = chunk.map_or_else(
                || label.to_string(),
                |k| format!("{label} | interval {k:02}"),
            );
            parts.push(part.finish(&name, color, roughness, metallic)?);
        }
    }
    Ok(())
}

fn track(v: &Value, support_floor: Option<f64>, drying: f64) -> R<(Vec<ProductMesh>, Aabb3)> {
    let data = roadway(v)?;
    let width = v["track_width_mm"]
        .as_f64()
        .filter(|w| (45. ..=90.).contains(w))
        .ok_or("invalid track width")?;
    let mut road = Part::default();
    let mut rails = Part::default();
    let mut lines = Part::default();
    let mut truss = Part::default();
    let floor = support_floor
        .unwrap_or_else(|| data.iter().map(|p| p.p.z).fold(f64::INFINITY, f64::min) - 50.);
    // The exported body starts just above the physical stage so its
    // stanchions neither protrude through it nor become coincident.
    if !floor.is_finite() {
        return Err("invalid support floor".into());
    }
    let fixed = Basis {
        x: Vec3::X,
        y: Vec3::Y,
        z: Vec3::Z,
    };
    let mut bounds = Aabb3::EMPTY;
    let mut parts = Vec::new();
    let split = support_floor.is_some();
    const CHUNK_POINTS: usize = 18;
    for i in 0..data.len() {
        if split && i != 0 && i % CHUNK_POINTS == 0 {
            track_chunk(
                &mut parts,
                Some(i / CHUNK_POINTS - 1),
                [&mut road, &mut rails, &mut lines, &mut truss],
                drying,
            )?;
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
        road_panel(&mut road, a, b, outer);
        for s in [-1., 1.] {
            guard(&mut rails, a, b, s, width);
        }
        if i % 7 < 3 {
            ribbon(&mut lines, a, b, -1.1, 1.1, 0.10);
        }
        if i % 14 == 0
            && a.z.z > 0.72
            && a.p.z - floor > if support_floor.is_some() { 12. } else { 24. }
        {
            let top = at(a, 0., -3.);
            let foot = Vec3::new(top.x, top.y, floor);
            truss.beam(foot, top, 4., 7)?;
            let lateral = a.y * 12.;
            truss.beam(foot, top + lateral, 2., 5)?;
            truss.beam(foot, top - lateral, 2., 5)?;
            truss.box_at(foot + Vec3::Z * 1.6, fixed, 13., 18., 3.2);
        }
    }
    track_chunk(
        &mut parts,
        split.then_some((data.len() - 1) / CHUNK_POINTS),
        [&mut road, &mut rails, &mut lines, &mut truss],
        drying,
    )?;
    if split {
        let source = v["track"].as_array().ok_or("missing closed road")?;
        parts.extend(rubber_deposits(source, &data, width * 0.5, drying)?);
    }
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
        // The profile is clockwise in (y,z). The first cap therefore uses
        // the profile order for its outward -x normal; the last reverses it.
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
    [
        [-w * 0.78, bottom],
        [-w, bottom + 1.5],
        [-w, top - 3.],
        [-w * 0.8, top],
        [w * 0.8, top],
        [w, top - 3.],
        [w, bottom + 1.5],
        [w * 0.78, bottom],
    ]
}
fn wheel(
    tire: &mut Part,
    rim: &mut Part,
    tread: &mut Part,
    p: Vec3,
    f: Basis,
    a: f64,
    r: f64,
    side: f64,
) -> R<()> {
    let ring = |s: f64, rad: f64, k: usize, n: usize| {
        let angle = a + TAU * (k % n) as f64 / n as f64;
        f.offset(p, rad * angle.cos(), s, rad * angle.sin())
    };
    let section = [
        (-5., r * 0.74),
        (-5.4, r * 0.91),
        (-4.2, r),
        (4.2, r),
        (5.4, r * 0.91),
        (5., r * 0.74),
    ];
    for j in 0..section.len() {
        let (s0, r0) = section[j];
        let (s1, r1) = section[(j + 1) % section.len()];
        for k in 0..32 {
            tire.quad([
                ring(s0, r0, k, 32),
                ring(s1, r1, k, 32),
                ring(s1, r1, k + 1, 32),
                ring(s0, r0, k + 1, 32),
            ]);
        }
    }
    let hub = f.offset(p, 0., side * 5.25, 0.);
    rim.beam(p, hub, r * 0.29, 12)?;
    for k in 0..6 {
        rim.beam(hub, ring(side * 5.05, r * 0.78, k, 6), 0.65, 5)?;
    }
    for k in (0..32).step_by(2) {
        tread.quad([
            ring(-4.5, r + 0.1, k, 32),
            ring(4.5, r + 0.1, k, 32),
            ring(4.5, r + 0.1, k + 1, 32),
            ring(-4.5, r + 0.1, k + 1, 32),
        ]);
    }
    Ok(())
}
fn car(v: &Value, index: usize) -> R<(Vec<ProductMesh>, Vec3, Basis)> {
    let frames = v["frames"].as_array().ok_or("missing car timeline")?;
    if frames.len() < 2 || frames.len() > 4096 || index >= frames.len() {
        return Err("invalid car frame number".into());
    }
    let q = &frames[index];
    let radius = v["wheel_radius_mm"]
        .as_f64()
        .filter(|x| (6. ..=17.).contains(x))
        .ok_or("invalid wheel radius")?;
    let ride = v["ride_height_mm"]
        .as_f64()
        .filter(|x| (10. ..=25.).contains(x))
        .ok_or("invalid ride height")?;
    let p = vec(&q["position_mm"])?;
    let f = basis(vec(&q["forward"])?, vec(&q["up"])?)?;
    let a = q["wheel_angle_rad"]
        .as_f64()
        .filter(|x| x.is_finite())
        .ok_or("invalid rolling angle")?;
    let spring: [f64; 4] = serde_json::from_value(q["suspension_mm"].clone())?;
    if spring.iter().any(|x| !x.is_finite() || x.abs() > 12.) {
        return Err("invalid suspension travel".into());
    }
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
        &[
            (-24., profile(16., 13., 15.)),
            (-12., profile(14., 12.5, 24.)),
            (3., profile(13., 12., 23.)),
            (16., profile(15., 10.5, 11.8)),
        ],
    );
    shell_mesh.box_at(f.offset(p, -5., 0., 23.2), f, 12., 22., 1.8);
    shell_mesh.box_at(f.offset(p, -33., 0., 20.), f, 7., 41., 1.9);
    for side in [-1., 1.] {
        shell_mesh.box_at(f.offset(p, -31., side * 12., 17.4), f, 2., 2., 4.7);
        decals.box_at(f.offset(p, 20., side * 3.4, 11.45), f, 12., 1.3, 0.6);
        lamps.box_at(f.offset(p, 41., side * 9., 7.), f, 2.4, 7., 1.4);
    }
    for (i, (x, y)) in [(25., 22.), (25., -22.), (-25., 22.), (-25., -22.)]
        .into_iter()
        .enumerate()
    {
        let p_wheel = f.offset(p, x, y, -ride + radius + spring[i]);
        wheel(
            &mut tire,
            &mut rim,
            &mut tread,
            p_wheel,
            f,
            a,
            radius,
            y.signum(),
        )?;
        let upper = f.offset(p, x, y * 0.67, 5.25);
        let lower = f.offset(p, x, y * 0.84, -ride + radius + spring[i] + 1.0);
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
/// Return only moving meshes so a cinematic may exchange a car pose
/// without rebuilding or mutating its saved static race track.
pub fn story_car(v: &Value, index: usize) -> R<Vec<ProductMesh>> {
    car(v, index).map(|(meshes, _, _)| meshes)
}

pub fn station(v: &Value, index: usize, overview: bool, backdrop: bool) -> R<Stage> {
    station_on_floor(v, index, overview, backdrop, None)
}

pub fn station_on_floor(
    v: &Value,
    index: usize,
    overview: bool,
    backdrop: bool,
    floor: Option<f64>,
) -> R<Stage> {
    station_on_floor_weather(v, index, overview, backdrop, floor, 0.)
}

pub fn station_on_floor_weather(
    v: &Value,
    index: usize,
    overview: bool,
    backdrop: bool,
    floor: Option<f64>,
    drying: f64,
) -> R<Stage> {
    if !drying.is_finite() || !(0. ..=1.).contains(&drying) {
        return Err("drying phase must be between zero and one".into());
    }
    let (mut parts, bounds) = track(v, floor, drying)?;
    let (car, p, f) = car(v, index)?;
    parts.extend(car);
    let center = (bounds.min + bounds.max) * 0.5;
    // Matte graphite/slate, beneath all modules, not a generated image backplate.
    if backdrop {
        parts.extend(checkerboard(
            center.x,
            center.y,
            bounds.min.z - 0.1,
            90.,
            28,
            18,
        )?);
    }
    let look = if overview {
        center + Vec3::Z * 22.
    } else {
        p + f.x * 18.
    };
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
    let opts = serde_json::from_value(
        json!({"samples":16,"max_depth":8,"seed":2036,"linear_exr":true,"tone_map":"aces_fitted",
        "lighting":{"environment":[0.46,0.52,0.65],"area_lights":[
            {"center":[x-145.,y-115.,z+280.],"u":[150.,0.,0.],"v":[0.,-85.,0.],"radiance":[5.0,4.6,4.0]},
            {"center":[x+125.,y+170.,z+170.],"u":[108.,0.,0.],"v":[0.,-82.,0.],"radiance":[2.3,3.8,5.1]}
        ]}}),
    )?;
    Ok((scene(parts), camera, opts))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check_import_preserves_facet_order(part: &Part) {
        use solidcraft_engine::kernel::Body;
        let points: Vec<_> = part.0.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
        let body = Body::from_packed_mesh(&points, &part.0.triangles, &[]).unwrap();
        let (native, facets) = body.triangle_mesh().unwrap();
        assert_eq!(facets.len(), part.0.triangles.len());
        for (i, (&a, &b)) in part.0.triangles.iter().zip(facets).enumerate() {
            assert_eq!(
                a.map(|j| part.0.positions[j as usize]),
                b.map(|j| native[j as usize]),
                "mesh importer changed orientation of facet {i}"
            );
        }
    }

    fn banked_points() -> [Road; 3] {
        [0., 0.3f64, -0.2]
            .into_iter()
            .enumerate()
            .map(|(i, bank)| Road {
                p: Vec3::new(i as f64 * 18., i as f64 * 5., i as f64 * 3.),
                y: Vec3::new(0., bank.cos(), bank.sin()),
                z: Vec3::new(0., -bank.sin(), bank.cos()),
                grounded: true,
            })
            .collect::<Vec<_>>()
            .try_into()
            .ok()
            .unwrap()
    }

    #[test]
    fn both_road_walls_keep_their_winding_through_native_import() {
        let p = banked_points();
        let mut road = Part::default();
        for pair in p.windows(2) {
            road_panel(&mut road, pair[0], pair[1], 31.);
        }
        check_import_preserves_facet_order(&road);
    }

    #[test]
    fn mirrored_safety_rails_keep_their_winding_through_native_import() {
        let p = banked_points();
        for sign in [-1., 1.] {
            let mut rail = Part::default();
            for pair in p.windows(2) {
                guard(&mut rail, pair[0], pair[1], sign, 62.);
            }
            check_import_preserves_facet_order(&rail);
        }
    }

    #[test]
    fn car_caps_keep_their_winding_through_native_import() {
        let mut body = Part::default();
        let f = basis(Vec3::X, Vec3::Z).unwrap();
        shell(
            &mut body,
            Vec3::ZERO,
            f,
            &[
                (-20., profile(12., -0.5, 15.)),
                (0., profile(15., 0., 17.)),
                (25., profile(11., 0.5, 13.)),
            ],
        );
        check_import_preserves_facet_order(&body);
    }

    #[test]
    fn rubber_clips_to_both_road_faces_and_remains_above_every_bank() {
        let a = Road {
            p: Vec3::new(0., 0., 0.),
            y: Vec3::Y,
            z: Vec3::Z,
            grounded: true,
        };
        let b = Road {
            p: Vec3::new(18., 2., 1.),
            y: Vec3::new(0., 0.8, 0.6),
            z: Vec3::new(0., -0.6, 0.8),
            grounded: true,
        };
        let mut mesh = Part::default();
        skid_patch(
            &mut mesh,
            a,
            b,
            31.,
            [[0.10, 0.35], [0.85, 0.32], [0.85, 0.56], [0.10, 0.59]],
        );
        assert_eq!(mesh.0.triangles.len(), 4);
        let lower = at(a, -31., 0.);
        let diagonal = at(b, 31., 0.) - lower;
        let planes = [
            (at(b, -31., 0.) - lower)
                .cross(diagonal)
                .normalized()
                .unwrap(),
            diagonal.cross(at(a, 31., 0.) - lower).normalized().unwrap(),
        ];
        for (i, face) in mesh.0.triangles.iter().enumerate() {
            let normal = planes[i / 2];
            for index in face {
                let d = (mesh.0.positions[*index as usize] - lower).dot(normal);
                assert!((0.10..0.22).contains(&d), "{i} lifted {d} mm");
                assert!(mesh.0.normals[*index as usize].dot(normal) > 0.99);
            }
        }
    }

    #[test]
    fn rubber_deposits_are_bounded_and_absent_on_airborne_track() {
        let source = vec![json!({"phase":"optical_chicane"}); 48];
        let make = |grounded| {
            (0..source.len())
                .map(|i| Road {
                    p: Vec3::new(i as f64 * 8., 0., 0.),
                    y: Vec3::Y,
                    z: Vec3::Z,
                    grounded,
                })
                .collect::<Vec<_>>()
        };
        let road = make(true);
        let marks = rubber_deposits(&source, &road, 31., 0.5).unwrap();
        assert_eq!(marks.len(), 2);
        let count = marks.iter().map(|m| m.mesh.triangles.len()).sum::<usize>();
        assert!((20..280).contains(&count), "{count} triangles");
        assert!(
            marks
                .iter()
                .flat_map(|m| &m.mesh.positions)
                .all(|p| p.y.abs() >= 14.
                    && p.y.abs() <= 29.
                    && (p.z - RUBBER_SURFACE_OFFSET).abs() < 1e-12)
        );
        assert!(
            rubber_deposits(&source, &make(false), 31., 0.5)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn wet_to_dry_changes_material_without_changing_track_identity() {
        assert!(wet_fraction(1, 0.) > wet_fraction(4, 0.));
        assert_eq!(wet_fraction(11, 0.), 0.);
        for k in 0..8 {
            assert!(wet_fraction(k, 0.) >= wet_fraction(k, 0.2));
            assert!(wet_fraction(k, 0.2) >= wet_fraction(k, 0.7));
            assert_eq!(wet_fraction(k, 1.), 0.);
        }
        let make = |phase| {
            let mut top = Part::default();
            top.tri([
                Vec3::new(0., 0., 0.),
                Vec3::new(1., 0., 0.),
                Vec3::new(0., 1., 0.),
            ]);
            let (mut a, mut b, mut c) = (Part::default(), Part::default(), Part::default());
            let mut parts = Vec::new();
            track_chunk(
                &mut parts,
                Some(1),
                [&mut top, &mut a, &mut b, &mut c],
                phase,
            )
            .unwrap();
            parts.pop().unwrap()
        };
        let (wet, dry) = (make(0.), make(1.));
        assert_eq!(wet.name, dry.name);
        assert_eq!(wet.mesh.positions, dry.mesh.positions);
        assert_eq!(wet.mesh.triangles, dry.mesh.triangles);
        assert!(
            wet.surface.unwrap().clear_coat().is_some()
                && dry.surface.unwrap().clear_coat().is_none()
        );
    }
}
