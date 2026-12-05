//! Independent, additive Opus V stations. Dimensions are millimetres.
use serde_json::json;
use solidcraft_geom::{Aabb3, Mesh, MeshGeom, Vec3Geom};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{ProductMesh, ProductScene, job::JobOptions, transmission::Transmission};
use solidcraft_viewport::{Camera, surface::OpaqueSurface};
use std::{error::Error, f64::consts::TAU, sync::Arc};

#[path = "perimeter_gallery.rs"]
mod perimeter_gallery;

pub fn scatter_materials(
    wood: &[(f64, f64, f64, u32)], trees: &[(f64, f64, f64, u32)],
) -> R<(Vec<ProductMesh>, Vec<ProductMesh>)> {
    perimeter_gallery::scatter_materials(wood, trees)
}

pub fn perimeter_props_at(kind:&str,name:&str,phase:f64)->R<Vec<ProductMesh>> {
    perimeter_gallery::build_at(kind,name,phase)
}

pub fn perimeter_props(kind: &str, name: &str) -> R<Vec<ProductMesh>> {
    perimeter_gallery::build(kind,name)
}

type R<T> = Result<T, Box<dyn Error>>;
type Station = (ProductScene, Camera, JobOptions);
const N: usize = 64;

pub fn station(name: &str, phase: f64) -> R<Station> {
    if !phase.is_finite() || !(0.0..=1.0).contains(&phase) {
        return Err("Opus V station phase must be finite and in [0, 1]".into());
    }
    let a = TAU * if phase == 1.0 { 0.0 } else { phase };
    let (parts, target, yaw, pitch, distance, fov) = match name {
        "optical" => (
            optical(a)?,
            [0., 5., 24.],
            -0.07 + 0.18 * a.sin(),
            0.31,
            205.,
            0.63,
        ),
        "materials" => (
            materials()?,
            [24. * a.sin(), 4., 5.],
            0.21 * a.sin(),
            0.58,
            191. - 28. * (1. - a.cos()),
            0.60,
        ),
        "mechanical" => (
            mechanical(a)?,
            [0., 4., 32. + 12. * (1. - a.cos())],
            -0.35 + 0.38 * a.sin(),
            0.39,
            183.,
            0.69,
        ),
        _ => return Err(format!("unknown Opus V station {name:?}").into()),
    };
    let camera = serde_json::from_value(
        json!({"target":target,"yaw":yaw,"pitch":pitch,"distance":distance,"fov":fov}),
    )?;
    let options = serde_json::from_value(json!({
        "samples":48,"seed":37,"max_depth":12,"linear_exr":true,
        "lighting":{"environment":[0.20,0.24,0.32],"area_lights":[
            {"center":[-36.+41.*a.sin(),-23.,94.],"u":[25.,0.,0.],"v":[0.,-13.,0.],"radiance":[5.0,3.8,2.7]},
            {"center":[64.,43.+21.*a.cos(),73.],"u":[19.,0.,0.],"v":[0.,-10.,0.],"radiance":[2.0,4.0,6.0]},
            {"center":[-60.,66.,70.],"u":[11.,0.,0.],"v":[0.,-13.,0.],"radiance":[2.2,2.8,4.5]}
        ]}
    }))?;
    let bounds = parts
        .iter()
        .fold(Aabb3::EMPTY, |b, p| b.union(&p.mesh.bounds()));
    Ok((
        ProductScene {
            meshes: parts,
            bounds,
        },
        camera,
        options,
    ))
}

fn v([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}
fn tri(m: &mut Mesh, p: [Vec3; 3]) {
    let n = (p[1] - p[0])
        .cross(p[2] - p[0])
        .normalized()
        .expect("nondegenerate station triangle");
    let i = m.positions.len() as u32;
    m.positions.extend(p);
    m.normals.extend([n; 3]);
    m.triangles.push([i, i + 1, i + 2]);
    m.tri_face.push(0);
}
fn quad(m: &mut Mesh, p: [Vec3; 4]) {
    tri(m, [p[0], p[1], p[2]]);
    tri(m, [p[0], p[2], p[3]]);
}
fn block(c: [f64; 3], d: [f64; 3]) -> Mesh {
    let mut m = Mesh::default();
    let [a, b, c0, d0, e, f, g, h] = [
        [-1., -1., -1.],
        [1., -1., -1.],
        [1., 1., -1.],
        [-1., 1., -1.],
        [-1., -1., 1.],
        [1., -1., 1.],
        [1., 1., 1.],
        [-1., 1., 1.],
    ]
    .map(|p| v(std::array::from_fn(|i| c[i] + d[i] * p[i] * 0.5)));
    for q in [
        [a, d0, c0, b],
        [e, f, g, h],
        [a, b, f, e],
        [b, c0, g, f],
        [c0, d0, h, g],
        [d0, a, e, h],
    ] {
        quad(&mut m, q);
    }
    m
}
fn spin(c: [f64; 3], r: f64, z: f64, a: f64) -> Vec3 {
    v([c[0] + r * a.cos(), c[1] + r * a.sin(), c[2] + z])
}
/// Positive, wrapped samples make all ring seams exactly closed.
fn annulus(c: [f64; 3], inner: f64, radii: &[f64], height: f64, turn: f64) -> Mesh {
    let n = radii.len();
    let mut m = Mesh::default();
    let point = |i: usize, r: f64, z: f64| spin(c, r, z, turn + TAU * (i % n) as f64 / n as f64);
    for i in 0..n {
        let j = (i + 1) % n;
        let r = radii[i];
        let s = radii[j];
        let (ob, oc, ot, ou) = (
            point(i, r, 0.),
            point(j, s, 0.),
            point(i, r, height),
            point(j, s, height),
        );
        quad(&mut m, [ob, oc, ou, ot]);
        if inner > 0. {
            let (ib, ic, it, iu) = (
                point(i, inner, 0.),
                point(j, inner, 0.),
                point(i, inner, height),
                point(j, inner, height),
            );
            for q in [[ic, ib, it, iu], [it, ot, ou, iu], [ib, ic, oc, ob]] {
                quad(&mut m, q);
            }
        } else {
            tri(&mut m, [point(0, 0., 0.), oc, ob]);
            tri(&mut m, [point(0, 0., height), ot, ou]);
        }
    }
    m
}
fn rgb([r, g, b]: [u8; 3]) -> Vec3 {
    let linear = |x: u8| {
        let s = x as f64 / 255.;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    Vec3::new(linear(r), linear(g), linear(b))
}
fn object(
    name: impl Into<String>,
    m: Mesh,
    color: [u8; 3],
    surface: OpaqueSurface,
    transmission: Option<Transmission>,
) -> ProductMesh {
    ProductMesh {
        name: name.into(),
        mesh: Arc::new(m),
        color,
        opacity: 1.,
        surface: Some(surface),
        transmission,
        faces: vec![],
    }
}
fn solid(
    name: impl Into<String>,
    m: Mesh,
    color: [u8; 3],
    metal: f64,
    rough: f64,
    ior: f64,
) -> R<ProductMesh> {
    Ok(object(
        name,
        m,
        color,
        OpaqueSurface::new(rgb(color), metal, rough, ior)?,
        None,
    ))
}
fn glass(name: &str, m: Mesh, ior: f64, a: [f64; 3]) -> R<ProductMesh> {
    Ok(object(
        name,
        m,
        [225; 3],
        OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?,
        Some(Transmission::new(v(a), None)?),
    ))
}
fn platform(name: &str) -> R<ProductMesh> {
    solid(
        name,
        block([0., 5., -4.], [190., 135., 7.8]),
        [34, 43, 59],
        0.,
        0.49,
        1.48,
    )
}

fn prism(x: f64, z: f64, angle: f64) -> Mesh {
    let mut m = Mesh::default();
    let p = |i: usize, h: f64| spin([x, 3., z], 17., h, angle + TAU * i as f64 / 3.);
    let (a, b, c, d, e, f) = (
        p(0, -16.),
        p(1, -16.),
        p(2, -16.),
        p(0, 16.),
        p(1, 16.),
        p(2, 16.),
    );
    tri(&mut m, [a, c, b]);
    tri(&mut m, [d, e, f]);
    for q in [[a, b, e, d], [b, c, f, e], [c, a, d, f]] {
        quad(&mut m, q);
    }
    m
}
// Cardinal samples denote exact geometric axes. Library trig at π/2 and
// π can return tiny nonzero residues, which are different retained dyadics
// and unnecessarily exhaust the exact interface-plane lattice.
fn lens_direction(i: usize) -> [f64; 2] {
    match i % N {
        0 => [1., 0.],
        k if k == N / 4 => [0., 1.],
        k if k == N / 2 => [-1., 0.],
        k if k == 3 * N / 4 => [0., -1.],
        k => {
            let (sin, cos) = (TAU * k as f64 / N as f64).sin_cos();
            [cos, sin]
        }
    }
}

/// Two spherical caps and a cylindrical edge, oriented along the optical axis (+Y).
fn lens(x: f64, z: f64) -> Mesh {
    let (aperture, curve, edge): (f64, f64, f64) = (17., 35., 1.8);
    let mut m = Mesh::default();
    let steps = 7;
    let rim = (curve * curve - aperture * aperture).sqrt();
    let p = |j: usize, i: usize, s: f64| {
        let r = aperture * j as f64 / steps as f64;
        let [cos, sin] = lens_direction(i);
        v([
            x + r * cos,
            1. + s * (edge + (curve * curve - r * r).sqrt() - rim),
            z + r * sin,
        ])
    };
    for i in 0..N {
        let k = i + 1;
        tri(&mut m, [p(0, 0, -1.), p(1, i, -1.), p(1, k, -1.)]);
        tri(&mut m, [p(0, 0, 1.), p(1, k, 1.), p(1, i, 1.)]);
        for j in 1..steps {
            quad(
                &mut m,
                [
                    p(j, i, -1.),
                    p(j + 1, i, -1.),
                    p(j + 1, k, -1.),
                    p(j, k, -1.),
                ],
            );
            quad(
                &mut m,
                [p(j, k, 1.), p(j + 1, k, 1.), p(j + 1, i, 1.), p(j, i, 1.)],
            );
        }
        quad(
            &mut m,
            [
                p(steps, i, -1.),
                p(steps, i, 1.),
                p(steps, k, 1.),
                p(steps, k, -1.),
            ],
        );
    }
    m
}
pub fn race_optic(kind: &str, center: Vec3) -> R<Vec<ProductMesh>> {
    let (label, mesh, ior, absorb) = match kind {
        "prism" => ("prism", prism(0., 0., 0.20), 1.62, [0.0012, 0.0007, 0.0003]),
        "lens" => ("lens", lens(0., 0.), 1.52, [0.0009, 0.0004, 0.0003]),
        "filter" => (
            "cyan filter",
            block([0.; 3], [35., 3.4, 29.]),
            1.50,
            [0.17, 0.038, 0.019],
        ),
        _ => return Err(format!("unknown chicane optic {kind:?}").into()),
    };
    let mid = (mesh.bounds().min + mesh.bounds().max) * 0.5;
    if mesh.positions.iter().any(|p| (*p - mid).len() > 26.) {
        return Err("chicane optic exceeds its swept-clearance envelope".into());
    }
    // Use the certified retained-mesh path for roadside optics. The track
    // spans the whole lap, so its body AABB crosses their AABBs even when its
    // triangles are disjoint. Subdivide within faces; retain the same shape.
    let mesh = if mesh.triangles.len() <= 12 {
        let mut refined = Mesh::default();
        for [a, b, c] in mesh
            .triangles
            .iter()
            .map(|t| t.map(|i| mesh.positions[i as usize]))
        {
            let face_center = (a + b + c) * (1. / 3.);
            tri(&mut refined, [a, b, face_center]);
            tri(&mut refined, [b, c, face_center]);
            tri(&mut refined, [c, a, face_center]);
        }
        refined
    } else {
        mesh
    };
    let optic = super::vehicle::translate(
        glass(&format!("Opus V | chicane {label}"), mesh, ior, absorb)?,
        center - mid,
    );
    let mount = super::vehicle::translate(
        solid(
            &format!("Opus V | chicane {label} mount"),
            block([0., 0., -26.], [13., 12., 15.]),
            [90, 111, 135],
            1.,
            0.32,
            1.5,
        )?,
        center,
    );
    Ok(vec![optic, mount])
}
fn optical(a: f64) -> R<Vec<ProductMesh>> {
    let mut out = vec![platform("Optical bench · 190 mm")?];
    for y in [-9., 15.] {
        out.push(solid(
            "Machined linear rail",
            block([0., y, 1.5], [170., 3.2, 2.4]),
            [98, 126, 150],
            1.0,
            0.29,
            1.5,
        )?);
    }
    for (x, z) in [(-55., 26.), (0., 26.), (53., 26. + 3. * a.sin())] {
        out.push(solid(
            "Indexed carriage",
            block([x, 3., 4.], [36., 34., 2.8]),
            [38, 69, 87],
            1.0,
            0.34,
            1.5,
        )?);
        out.push(solid(
            "Floating witness mount",
            block([x, 3., (z - 19. + 5.4) * 0.5], [13., 11., z - 24.4]),
            [90, 111, 135],
            1.0,
            0.33,
            1.5,
        )?);
    }
    out.push(glass(
        "Flint-like triangular prism · IOR 1.62",
        prism(-55., 26., 0.25 + 0.47 * a.sin()),
        1.62,
        [0.0012, 0.0007, 0.0003],
    )?);
    out.push(glass(
        "35 mm radius biconvex crown lens",
        lens(0., 26.),
        1.52,
        [0.0009, 0.0004, 0.0003],
    )?);
    out.push(glass(
        "3.4 mm absorptive cyan filter",
        block(
            [53., 1. + 5. * a.cos(), 26. + 3. * a.sin()],
            [35., 3.4, 29.],
        ),
        1.50,
        [0.34, 0.038, 0.019],
    )?);
    out.push(solid(
        "Optical resolution chart · ceramic",
        block([0., 39., 26.], [162., 2., 38.]),
        [225, 227, 218],
        0.,
        0.69,
        1.47,
    )?);
    for (x, bars) in [(-55., 7), (0., 10), (53., 7)] {
        for j in 0..bars {
            let s = j as f64 - (bars - 1) as f64 * 0.5;
            out.push(solid(
                "Resolution chart fiducial",
                block(
                    [x + 3.3 * s, 37.9, 27.],
                    [0.68 + 0.09 * j as f64, 0.12, 26. - s.abs() * 1.7],
                ),
                [20, 27, 42],
                0.,
                0.63,
                1.47,
            )?);
        }
    }
    Ok(out)
}

fn coupon(x: f64, y: f64, f: impl Fn(f64, f64) -> f64) -> Mesh {
    let mut m = Mesh::default();
    let nu = 72;
    let nv = 46;
    let p = |i: usize, j: usize| {
        let u = 46. * i as f64 / nu as f64 - 23.;
        let w = 29. * j as f64 / nv as f64 - 14.5;
        v([x + u, y + w, 4. + f(u, w)])
    };
    for i in 0..nu {
        for j in 0..nv {
            quad(&mut m, [p(i, j), p(i + 1, j), p(i + 1, j + 1), p(i, j + 1)]);
        }
    }
    m
}
fn materials() -> R<Vec<ProductMesh>> {
    let mut out = vec![platform("Macro archive stage")?];
    for (id, name, color, metallic, rough, ior) in [
        (0, "Open-pore oak", "wood", 0., 0.42, 1.48),
        (1, "Injection-molded ABS", "abs", 0., 0.31, 1.47),
        (
            2,
            "FDM PETG · 0.24 mm layer witness",
            "petg",
            0.,
            0.34,
            1.56,
        ),
        (3, "Siped EPDM rubber", "rubber", 0., 0.73, 1.50),
        (
            4,
            "Baked enamel paint · curved highlight",
            "paint",
            0.,
            0.17,
            1.51,
        ),
        (5, "Machined aluminum", "metal", 1., 0.24, 1.5),
    ] {
        let x = 55. * ((id % 3) as f64 - 1.);
        let y = -25. + 41. * (id / 3) as f64;
        let color = match color {
            "wood" => [169, 103, 54],
            "abs" => [47, 118, 180],
            "petg" => [209, 80, 40],
            "rubber" => [46, 50, 59],
            "paint" => [151, 35, 93],
            _ => [209, 218, 228],
        };
        out.push(solid(
            "Macro material witness base",
            block([x, y, 1.9], [46., 29., 3.8]),
            color,
            metallic,
            rough,
            ior,
        )?);
        let mesh = coupon(x, y, |u, w| {
            let edge = (1. - (u.abs() / 23.).powi(8)) * (1. - (w.abs() / 14.5).powi(8));
            edge * match id {
                0 => {
                    0.37 + 0.14
                        * (4.4 * w + 0.65 * (0.21 * u).sin() + 0.34 * (0.83 * u).sin()).cos()
                        + 0.06 * (8.1 * w + (0.7 * u).cos()).cos()
                }
                1 => 0.46 + 0.055 * (4.7 * u + 3.3 * w).sin() * (2.5 * u - 5.8 * w).cos(),
                2 => 0.26 + 0.64 * (0.19 * w).sin().abs() + 0.08 * (TAU * w / 1.26).cos(),
                3 => 0.44 + 0.35 * (0.68 * w + 0.30 * u.abs()).sin().abs().powi(3),
                4 => 5. * (1. - (u / 25.).powi(2)),
                _ => 0.51 + 0.075 * (5.2 * w).cos() + 0.049 * (4.4 * u).sin(),
            }
        });
        let mut finish = solid(name, mesh, color, metallic, rough, ior)?;
        if id == 4 {
            use solidcraft_viewport::clear_coat::ClearCoat;
            finish.surface = Some(
                OpaqueSurface::new(rgb(color), 0., 0.39, ior)?
                    .with_clear_coat(ClearCoat::new(0.82, 0.14, 1.49)?),
            );
        }
        out.push(finish);
        // Longitudinal finish separately exposes wood tone without relying on a baked texture.
        if id == 0 {
            let mut grain = Mesh::default();
            let top = |u: f64, w: f64| {
                let edge = (1. - (u.abs() / 23.).powi(8)) * (1. - (w.abs() / 14.5).powi(8));
                4.07 + edge
                    * (0.37
                        + 0.14
                            * (4.4 * w + 0.65 * (0.21 * u).sin() + 0.34 * (0.83 * u).sin()).cos()
                        + 0.06 * (8.1 * w + (0.7 * u).cos()).cos())
            };
            for row in -6..=6 {
                for i in 0..72 {
                    let u = 42. * i as f64 / 72. - 21.;
                    let next = 42. * (i + 1) as f64 / 72. - 21.;
                    let w = |s: f64| {
                        row as f64 * 1.94
                            + 0.52 * (0.21 * s).sin()
                            + 0.20 * (0.83 * s + (row as f64) * 0.2).sin()
                    };
                    let p = |s: f64, t: f64| v([x + s, y + t, top(s, t)]);
                    quad(
                        &mut grain,
                        [
                            p(u, w(u)),
                            p(next, w(next)),
                            p(next, w(next) + 0.23),
                            p(u, w(u) + 0.23),
                        ],
                    );
                }
            }
            out.push(solid(
                "Oak earlywood · mm-scale curved grain",
                grain,
                [105, 57, 31],
                0.,
                0.50,
                1.48,
            )?);
        }
        if id == 2 {
            let mut layers = Mesh::default();
            for j in 1..=15 {
                let z = 0.24 * j as f64;
                quad(
                    &mut layers,
                    [
                        v([x - 22.8, y - 14.54, z]),
                        v([x + 22.8, y - 14.54, z]),
                        v([x + 22.8, y - 14.62, z + 0.065]),
                        v([x - 22.8, y - 14.62, z + 0.065]),
                    ],
                );
            }
            out.push(solid(
                "15 exterior FDM roads · 0.24 mm layer spacing",
                layers,
                [177, 58, 27],
                0.,
                0.40,
                1.56,
            )?);
        }
    }
    Ok(out)
}

fn mechanical(a: f64) -> R<Vec<ProductMesh>> {
    let mut out = vec![platform("Mechanical stage")?];
    let e = (1. - a.cos()) * 0.5;
    let spin_phase = 2. * a;
    let circles = [
        (29., 20., 2.5, 8., [92, 121, 160]),
        (26., 10., 5.0, 11., [154, 156, 163]),
        (31., 20., 3.0, 16., [185, 104, 57]),
        (23., 5.5, 4.0, 20., [182, 199, 217]),
        (21., 11., 2.0, 27., [78, 126, 159]),
    ];
    out.push(solid(
        "Stationary pedestal",
        annulus([0., 5., 0.1], 0., &[36.; N], 7.8, 0.),
        [45, 63, 82],
        0.0,
        0.37,
        1.5,
    )?);
    for (i, (r, hole, h, z, color)) in circles.into_iter().enumerate() {
        let c = [0., 5., z + e * (4. * i as f64 + 5.)];
        let tooth = if i == 2 { 1.8 } else { 0.0 };
        let profile: Vec<f64> = (0..128)
            .map(|k| {
                r + if k % 8 == 2 || k % 8 == 3 || k % 8 == 4 || k % 8 == 5 {
                    tooth
                } else {
                    0.
                }
            })
            .collect();
        out.push(solid(
            format!("Rotor stack · layer {i}"),
            annulus(c, hole, &profile, h, spin_phase * (1. + i as f64 * 0.5)),
            color,
            1.0,
            0.23 + i as f64 * 0.045,
            1.5,
        )?);
    }
    let rotor = [0., 5., 22. + e * 19.];
    let mut blades = Mesh::default();
    for i in 0..12 {
        let theta = spin_phase + TAU * i as f64 / 12.;
        let p = |r, delta, h| spin(rotor, r, h, theta + delta);
        let [a, b, c, d, e, f, g, h] = [
            p(6., 0., 0.),
            p(20., 0.27, 0.5),
            p(21., 0.39, 0.5),
            p(6., 0.24, 0.),
            p(6., 0., 5.),
            p(20., 0.27, 3.3),
            p(21., 0.39, 3.3),
            p(6., 0.24, 5.),
        ];
        for q in [
            [a, d, c, b],
            [e, f, g, h],
            [a, b, f, e],
            [b, c, g, f],
            [c, d, h, g],
            [d, a, e, h],
        ] {
            quad(&mut blades, q);
        }
    }
    out.push(solid(
        "Twelve swept impeller blades",
        blades,
        [174, 192, 218],
        1.0,
        0.21,
        1.5,
    )?);
    out.push(solid(
        "Polished drive shaft",
        annulus([0., 5., 7.9 + 10. * e], 0., &[4.8; N], 23., 0.),
        [188, 200, 215],
        1.0,
        0.14,
        1.5,
    )?);
    for i in 0..8 {
        let t = TAU * i as f64 / 8.;
        let r = 27. + 18. * e;
        let x = r * t.cos();
        let y = 5. + r * t.sin();
        let z = 8.5 + 32. * e;
        out.push(solid(
            "Captive fastener · shank",
            annulus([x, y, z], 0., &[1.2; 24], 7.5, t),
            [160, 180, 200],
            1.0,
            0.27,
            1.5,
        )?);
        out.push(solid(
            "Captive fastener · six flats",
            annulus([x, y, z + 7.5], 0., &[2.6; 6], 2.2, t),
            [214, 181, 125],
            1.0,
            0.28,
            1.5,
        )?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn lens_cardinals_are_exact_without_changing_tessellation() {
        assert_eq!(lens_direction(0), [1., 0.]);
        assert_eq!(lens_direction(N / 4), [0., 1.]);
        assert_eq!(lens_direction(N / 2), [-1., 0.]);
        assert_eq!(lens_direction(N * 3 / 4), [0., -1.]);
        assert_eq!(lens_direction(N), lens_direction(0));
        assert_eq!(lens(0., 26.).triangles.len(), 1792);
    }

    #[test]
    fn stations_reject_invalid_phase_and_close_exactly() -> R<()> {
        for name in ["optical", "materials", "mechanical"] {
            for bad in [f64::NAN, f64::INFINITY, -0.5, 1.01] {
                assert!(station(name, bad).is_err());
            }
            let (start, _, _) = station(name, 0.)?;
            let (end, _, _) = station(name, 1.)?;
            let (middle, _, _) = station(name, 0.5)?;
            assert_eq!(start.meshes.len(), end.meshes.len());
            assert!(
                start
                    .meshes
                    .iter()
                    .zip(&end.meshes)
                    .all(|(a, b)| a.name == b.name
                        && a.mesh.positions == b.mesh.positions
                        && a.mesh.triangles == b.mesh.triangles)
            );
            assert_eq!(middle.meshes.len(), start.meshes.len());
            if name != "materials" {
                assert!(
                    start
                        .meshes
                        .iter()
                        .zip(&middle.meshes)
                        .any(|(a, b)| a.mesh.positions != b.mesh.positions)
                );
            }
        }
        assert!(station("unknown", 0.).is_err());
        Ok(())
    }

    #[test]
    fn each_closed_optic_has_oriented_edges_at_every_pose() -> R<()> {
        for phase in [0., 0.25, 0.50, 0.75, 1.] {
            let (scene, _, _) = station("optical", phase)?;
            let glass: Vec<_> = scene
                .meshes
                .iter()
                .filter(|p| p.transmission.is_some())
                .collect();
            assert_eq!(glass.len(), 3);
            for item in glass {
                let mesh = &item.mesh;
                let id = |i: u32| {
                    let p = mesh.positions[i as usize];
                    [p.x, p.y, p.z].map(|x| if x == 0. { 0 } else { x.to_bits() })
                };
                let mut edges = BTreeMap::<_, (u32, i16)>::new();
                for &[i, j, k] in &mesh.triangles {
                    for (a, b) in [(id(i), id(j)), (id(j), id(k)), (id(k), id(i))] {
                        assert_ne!(a, b);
                        let (key, step) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
                        let e = edges.entry(key).or_default();
                        e.0 += 1;
                        e.1 += step;
                    }
                }
                assert!(
                    edges
                        .values()
                        .all(|&(degree, winding)| degree == 2 && winding == 0),
                    "{}",
                    item.name
                );
            }
        }
        Ok(())
    }
}
