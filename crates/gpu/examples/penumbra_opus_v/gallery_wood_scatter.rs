//! Original offcuts with varied geometry, orientation, wood and bark finishes.
use super::{R, quad, solid, tri};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;

type Batch = [Mesh; 6];

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}
fn batches() -> Batch {
    std::array::from_fn(|_| Mesh::default())
}

fn hashed(id: &str) -> u64 {
    id.bytes().fold(0xcbf29ce484222325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}
fn sample(h: u64, lane: u32) -> f64 {
    let n = h.wrapping_add(u64::from(lane).wrapping_mul(0x9e3779b97f4a7c15));
    let n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    let n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((n ^ (n >> 31)) >> 11) as f64 / 9007199254740992.
}

fn placed(dst: &mut Batch, src: Batch, x: f64, y: f64, yaw: f64, tip: f64, roll: f64) {
    let (a, b) = yaw.sin_cos();
    let (c, d) = tip.sin_cos();
    let (e, f) = roll.sin_cos();
    let rotate = |q: Vec3| {
        let q = v(q.x, q.y * f - q.z * e, q.y * e + q.z * f);
        let q = v(q.x * d + q.z * c, q.y, -q.x * c + q.z * d);
        v(q.x * b - q.y * a, q.x * a + q.y * b, q.z)
    };
    let floor = src
        .iter()
        .flat_map(|m| &m.positions)
        .map(|p| rotate(*p).z)
        .fold(f64::INFINITY, f64::min);
    for (out, inn) in dst.iter_mut().zip(src) {
        for t in inn.triangles {
            tri(
                out,
                t.map(|i| rotate(inn.positions[i as usize]) + v(x, y, 0.12 - floor)),
            );
        }
    }
}

/// Split end and mild cup/rocking in the top, rather than a rectangular prism.
fn board(l: f64, w: f64, h: f64, base: usize, grain: usize, phase: f64) -> Batch {
    let mut m = batches();
    let edges = [
        (0., -0.44, 0.38, 0.0, 0.0),
        (0.14, -0.50, 0.46, 0.0, 0.0),
        (0.32, -0.47, 0.51, 0.0, 0.0),
        (0.57, -0.45, 0.46, 0.0, 0.0),
        (0.78, -0.54, 0.50, 0.0, 0.0),
        (1.0, -0.41, 0.33, -0.05, 0.035),
    ];
    let at = |i: usize, t: f64, below: bool| {
        let (s, a, b, c, d) = edges[i];
        let x = (s - 0.5 + c + (d - c) * t) * l;
        let y = (a + (b - a) * t) * w;
        let z = 0.050 * x * (phase + s * 3.1).sin() + (t - 0.5) * (t - 0.5) * 1.3;
        v(x, y, z - if below { h } else { 0. })
    };
    for i in 0..edges.len() - 1 {
        let j = i + 1;
        // Top plane of each ruled slice across board width.
        quad(
            &mut m[base],
            [
                at(i, 0., false),
                at(j, 0., false),
                at(j, 1., false),
                at(i, 1., false),
            ],
        );
        quad(
            &mut m[base],
            [
                at(i, 1., true),
                at(j, 1., true),
                at(j, 0., true),
                at(i, 0., true),
            ],
        );
        quad(
            &mut m[base],
            [
                at(i, 0., true),
                at(j, 0., true),
                at(j, 0., false),
                at(i, 0., false),
            ],
        );
        quad(
            &mut m[base],
            [
                at(i, 1., false),
                at(j, 1., false),
                at(j, 1., true),
                at(i, 1., true),
            ],
        );
        for k in 0..14 {
            let at_band = |i: usize, offset: f64| {
                let t = 0.055 + k as f64 / 15.52;
                let wave = 0.021 * (edges[i].0 * 13. + k as f64 * 0.71 + phase).sin();
                let t = t + wave + offset;
                at(i, t, false) + v(0., 0., 0.09 + 1.3 * (0.25 - (t - 0.5) * (t - 0.5)))
            };
            quad(
                &mut m[grain],
                [
                    at_band(i, 0.),
                    at_band(j, 0.),
                    at_band(j, 0.010),
                    at_band(i, 0.010),
                ],
            );
        }
    }
    for i in [0, edges.len() - 1] {
        let p = [
            at(i, 0., true),
            at(i, 0., false),
            at(i, 1., false),
            at(i, 1., true),
        ];
        quad(
            &mut m[base],
            if i == 0 { p } else { [p[3], p[2], p[1], p[0]] },
        );
    }
    m
}

fn half_log(l: f64, r: f64, phase: f64) -> Batch {
    let mut m = batches();
    const N: usize = 24;
    let point = |s: f64, a: f64, z: f64| {
        let rad = r * (1. - 0.20 * s) * (1. + 0.10 * (a * 11. + phase + s * 2.).sin());
        v(
            l * (s - 0.5) + 0.58 * a.sin() * (s - 0.5),
            rad * a.cos() + s * 0.80,
            rad * a.sin() + z,
        )
    };
    for j in 0..4 {
        let a = j as f64 / 4.;
        let b = (j + 1) as f64 / 4.;
        for i in 0..N {
            let t = std::f64::consts::PI * i as f64 / N as f64;
            let u = std::f64::consts::PI * (i + 1) as f64 / N as f64;
            let mat = if i % 9 == 0 || (j + i) % 7 == 0 { 2 } else { 5 };
            quad(
                &mut m[mat],
                [
                    point(a, t, 0.),
                    point(b, t, 0.),
                    point(b, u, 0.),
                    point(a, u, 0.),
                ],
            );
        }
        quad(
            &mut m[0],
            [
                point(a, 0., 0.),
                point(b, 0., 0.),
                point(b, std::f64::consts::PI, 0.),
                point(a, std::f64::consts::PI, 0.),
            ],
        );
    }
    // Growth arcs on the end faces (thin ribbons, not ink lines or a texture).
    for end in [0., 1.] {
        let c = v((end - 0.5) * l, end * 0.80, 0.);
        for i in 0..N {
            let t = std::f64::consts::PI * i as f64 / N as f64;
            let u = std::f64::consts::PI * (i + 1) as f64 / N as f64;
            let mut fan = [c, point(end, t, 0.), point(end, u, 0.)];
            if end > 0.5 {
                fan.swap(1, 2);
            }
            tri(&mut m[1], fan);
            for k in 1..5 {
                let frac = 0.16 * k as f64;
                let f =
                    |a, scale| c + (point(end, a, 0.) - c) * scale + v((end - 0.5) * 0.82, 0., 0.);
                let mut ring = [
                    f(t, frac),
                    f(u, frac),
                    f(u, frac + 0.026),
                    f(t, frac + 0.026),
                ];
                if end > 0.5 {
                    ring.reverse();
                }
                quad(&mut m[2], ring);
            }
        }
    }
    m
}

fn torn_ply(l: f64, w: f64) -> Batch {
    let mut m = batches();
    // Weighted, slightly differing edge coordinates intentionally expose
    // individual thin veneers along the jagged end, rather than a sticker.
    let shape = [
        (-0.49, -0.37),
        (-0.42, -0.52),
        (0.35, -0.45),
        (0.53, -0.31),
        (0.36, -0.16),
        (0.50, -0.06),
        (0.41, 0.03),
        (0.36, 0.13),
        (0.51, 0.25),
        (0.45, 0.43),
        (-0.37, 0.54),
        (-0.55, 0.32),
    ];
    for j in 0..8 {
        let z = j as f64 * 0.43;
        let delta = if j % 2 == 0 { 0.22 } else { -0.20 };
        let at = |i: usize, z: f64| {
            let (x, y) = shape[i % shape.len()];
            v(x * l + if x > 0. { delta } else { 0. }, y * w, z)
        };
        let m = &mut m[if j % 2 == 0 { 1 } else { 4 }];
        for i in 0..shape.len() {
            let u = at(i, z);
            let v0 = at(i + 1, z);
            let a = at(i, z + 0.405);
            let b = at(i + 1, z + 0.405);
            quad(m, [u, v0, b, a]);
            tri(m, [v(0., 0., z + 0.405), a, b]);
            tri(m, [v(0., 0., z), v0, u]);
        }
    }
    m
}

pub(super) fn scraps(id: &str) -> R<Vec<ProductMesh>> {
    let h = hashed(id);
    let mut m = batches();
    for (i, (x, y, yaw, tip, roll)) in [
        (-41., -16., -0.64, 0.13, -0.19),
        (2., -19., 0.52, -0.30, 0.40),
        (39., -13., -0.39, -0.24, 0.12),
        (-33., 20., 0.34, 0.34, -0.29),
        (15., 20., -0.48, 0.28, 0.26),
        (48., 21., 0.79, -0.23, -0.34),
    ]
    .into_iter()
    .enumerate()
    {
        let q = sample(h, i as u32 * 4);
        let size = 0.86 + q * 0.25;
        let piece = match i {
            0 => board(33. * size, 12., 1.9, 0, 2, q * 5.),
            1 => half_log(29. * size, 7.15, q * 6.),
            2 => torn_ply(30. * size, 15.2),
            3 => board(35. * size, 10.8, 3.8, 2, 5, q * 7.),
            4 => board(31. * size, 9.3, 2.25, 3, 4, q * 5.),
            _ => board(25. * size, 5.3, 2.6, 4, 0, q * 7.),
        };
        placed(
            &mut m,
            piece,
            x + (sample(h, i as u32 * 4 + 1) - 0.5) * 5.,
            y + (sample(h, i as u32 * 4 + 2) - 0.5) * 5.,
            yaw + (sample(h, i as u32 * 4 + 3) - 0.5) * 0.45,
            tip,
            roll,
        );
    }
    let materials = [
        ("honey oak and split face", [171, 108, 58], 0.56),
        ("pale birch veneer and growth rings", [218, 175, 113], 0.61),
        ("oiled walnut darker figure", [103, 59, 39], 0.48),
        ("silvery natural maple", [218, 193, 144], 0.58),
        ("cherry and exposed cross-ply", [153, 79, 51], 0.61),
        ("rough chestnut bark and deep pores", [70, 45, 33], 0.79),
    ];
    m.into_iter()
        .zip(materials)
        .map(|(mesh, (name, c, r))| solid(&format!("{id} · {name}"), mesh, c, 0., r, 1.49))
        .collect()
}
