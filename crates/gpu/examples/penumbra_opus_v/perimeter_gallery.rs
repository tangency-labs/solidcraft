//! Additive opaque material set for Opus V. Geometry and dimensions are
//! authored here; the wood grain is procedural geometry, not a scan.
use super::{R, block, quad, solid, tri};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;
use solidcraft_viewport::clear_coat::ClearCoat;
use std::f64::consts::TAU;

#[path = "gallery_contact_check.rs"]
mod gallery_contact_check;
#[path = "gallery_crane.rs"]
mod gallery_crane;
#[path = "gallery_forest.rs"]
mod gallery_forest;
#[path = "gallery_guitar_detail.rs"]
mod gallery_guitar_detail;
#[path = "gallery_humanoid.rs"]
mod gallery_humanoid;
#[path = "gallery_industry_campus.rs"]
mod gallery_industry_campus;
#[path = "gallery_industry_detail.rs"]
mod gallery_industry_detail;
#[path = "gallery_industry_network.rs"]
mod gallery_industry_network;
#[path = "gallery_les_paul.rs"]
mod gallery_les_paul;
#[path = "gallery_magi.rs"]
mod gallery_magi;
#[path = "gallery_pit.rs"]
mod gallery_pit;
#[path = "gallery_rock_faces.rs"]
mod gallery_rock_faces;
#[path = "gallery_wood_detail.rs"]
mod gallery_wood_detail;
#[path = "gallery_track_story.rs"]
mod gallery_track_story;
#[path = "gallery_wood_scatter.rs"]
mod gallery_wood_scatter;

fn ring(r: f64, a: f64, z: f64) -> Vec3 {
    Vec3::new(r * a.cos(), r * a.sin(), z)
}

fn append(dst: &mut Mesh, src: &Mesh, shift: Vec3) {
    for t in &src.triangles {
        tri(dst, t.map(|i| src.positions[i as usize] + shift));
    }
}

fn tube(dst: &mut Mesh, profile: &[(f64, f64)], segments: usize) {
    for (i, &(r, z)) in profile.iter().enumerate() {
        let (r1, z1) = profile[(i + 1) % profile.len()];
        for ix in 0..segments {
            let a = TAU * ix as f64 / segments as f64;
            let b = TAU * (ix + 1) as f64 / segments as f64;
            quad(
                dst,
                [
                    ring(r, a, z),
                    ring(r, b, z),
                    ring(r1, b, z1),
                    ring(r1, a, z1),
                ],
            );
        }
    }
}

fn coat(mut p: ProductMesh, weight: f64, rough: f64) -> R<ProductMesh> {
    let c = ClearCoat::new(weight, rough, 1.49)?;
    p.surface = p.surface.map(|s| s.with_clear_coat(c));
    Ok(p)
}

fn wood(id: &str, turned: bool) -> R<Vec<ProductMesh>> {
    let mut tone = [Mesh::default(), Mesh::default(), Mesh::default()];
    if turned {
        let rings: [(f64, f64); 17] = [
            (42., 1.),
            (55., 6.),
            (72., 22.),
            (83., 41.),
            (84., 66.),
            (76., 89.),
            (65., 108.),
            (47., 128.),
            (44., 145.),
            (46., 154.),
            (40., 157.),
            (36., 151.),
            (32., 135.),
            (41., 112.),
            (59., 72.),
            (52., 24.),
            (37., 5.),
        ];
        for (j, &(r, z)) in rings.iter().enumerate() {
            let (r1, z1) = rings[(j + 1) % rings.len()];
            let steps = ((z1 - z).abs() / 3.0_f64).ceil().max(1.) as usize;
            for k in 0..steps {
                let t = k as f64 / steps as f64;
                let t1 = (k + 1) as f64 / steps as f64;
                let point = |u: f64, t: f64| {
                    let h = z + (z1 - z) * t;
                    let rad = r + (r1 - r) * t;
                    let w =
                        u + 0.030 * (h * 0.042 + 3. * u).sin() + 0.012 * (h * 0.13 - 7. * u).sin();
                    ring(rad * (1. + 0.035 * (5. * u).cos()), w, h)
                };
                for i in 0..96 {
                    let a = TAU * i as f64 / 96.;
                    let b = TAU * (i + 1) as f64 / 96.;
                    let lane = match (i * 37 + i / 11 * 19) % 23 {
                        0 | 4 | 8 | 11 => 2,
                        3 | 9 | 16 | 20 => 1,
                        _ => 0,
                    };
                    quad(
                        &mut tone[lane],
                        [point(a, t), point(b, t), point(b, t1), point(a, t1)],
                    );
                }
            }
        }
        let base = block([0., 0., 2.], [70., 70., 4.]);
        append(&mut tone[0], &base, Vec3::new(0., 0., 0.));
    } else {
        for tier in 0..3 {
            let z = 5. + tier as f64 * 12.;
            let w = 82. - tier as f64 * 7.;
            let body = block([0., 0., z], [2. * w, 92., 10.]);
            append(&mut tone[tier % 2], &body, Vec3::new(0., 0., 0.));
        }
        let point = |x: f64, y: f64| {
            Vec3::new(
                x,
                y + 2.2 * (x * 0.055 + y * 0.27).sin() + 0.72 * (x * 0.24).sin(),
                34.04,
            )
        };
        for j in -9..=9 {
            for i in 0..48 {
                let a = -65. + 130. * i as f64 / 48.;
                let b = -65. + 130. * (i + 1) as f64 / 48.;
                let y = j as f64 * 4.3;
                let width = if j % 3 == 0 { 1.8 } else { 0.62 };
                quad(
                    &mut tone[2],
                    [
                        point(a, y),
                        point(b, y),
                        point(b, y + width),
                        point(a, y + width),
                    ],
                );
            }
        }
    }
    let pal = if turned {
        [[174, 116, 69], [205, 151, 96], [118, 64, 32]]
    } else {
        [[93, 54, 38], [138, 83, 56], [60, 33, 23]]
    };
    tone.into_iter()
        .zip(pal)
        .enumerate()
        .map(|(i, (mesh, color))| {
            let p = solid(
                &format!("{id} · grain tone {}", i + 1),
                mesh,
                color,
                0.,
                if turned { 0.43 } else { 0.31 },
                1.49,
            )?;
            if turned { Ok(p) } else { coat(p, 0.48, 0.22) }
        })
        .collect()
}

fn plastic(id: &str) -> R<Vec<ProductMesh>> {
    let mut amber = Mesh::default();
    let mut teal = Mesh::default();
    tube(
        &mut amber,
        &[
            (13., 1.),
            (47., 1.),
            (58., 10.),
            (58., 54.),
            (48., 67.),
            (40., 70.),
            (33., 64.),
            (39., 53.),
            (39., 12.),
            (13., 12.),
        ],
        72,
    );
    for i in 0..14 {
        let a = TAU * i as f64 / 14.;
        let p = ring(46., a, 56.);
        append(&mut teal, &block([0., 0., 0.], [8., 8., 22.]), p);
    }
    Ok(vec![
        solid(
            &format!("{id} · injection-moulded amber ABS"),
            amber,
            [218, 98, 36],
            0.,
            0.26,
            1.53,
        )?,
        coat(
            solid(
                &format!("{id} · teal nylon grips"),
                teal,
                [44, 135, 150],
                0.,
                0.35,
                1.52,
            )?,
            0.25,
            0.25,
        )?,
    ])
}

fn tires(id: &str, count: usize) -> R<Vec<ProductMesh>> {
    let mut mesh = Mesh::default();
    let mut lugs = Mesh::default();
    for i in 0..count {
        let z = 4. + i as f64 * 24.;
        tube(
            &mut mesh,
            &[
                (32., z),
                (43., z),
                (53., z + 4.),
                (57., z + 9.),
                (57., z + 15.),
                (53., z + 20.),
                (44., z + 22.),
                (32., z + 22.),
                (30., z + 19.),
                (30., z + 3.),
            ],
            80,
        );
        for j in 0..40 {
            let a = TAU * j as f64 / 40. + i as f64 * 0.22;
            for k in 0..2 {
                let b = a + k as f64 * 0.09;
                quad(
                    &mut lugs,
                    [
                        ring(57.7, b, z + 5. + k as f64 * 8.),
                        ring(57.7, b + 0.065, z + 7. + k as f64 * 8.),
                        ring(57.7, b + 0.089, z + 12. + k as f64 * 8.),
                        ring(57.7, b + 0.026, z + 10. + k as f64 * 8.),
                    ],
                );
            }
        }
    }
    Ok(vec![
        solid(
            &format!("{id} · rubber sidewalls"),
            mesh,
            [30, 33, 37],
            0.,
            0.74,
            1.52,
        )?,
        solid(
            &format!("{id} · staggered tread"),
            lugs,
            [43, 45, 46],
            0.,
            0.83,
            1.52,
        )?,
    ])
}

fn print(id: &str, twisted: bool) -> R<Vec<ProductMesh>> {
    let mut mesh = Mesh::default();
    let layers = if twisted { 140 } else { 82 };
    let point = |j: usize, i: usize| {
        let a = TAU * i as f64 / 48.;
        let z = 0.80 * j as f64;
        let f = j as f64 / layers as f64;
        let p = z / 0.80;
        let r = if twisted {
            42. + 12. * (6. * a - 4.1 * f).sin() + 12. * (TAU * f * 0.83).sin()
        } else {
            40. + 9. * (3. * a + TAU * f).sin() + 8. * (TAU * f).sin()
        };
        ring(r + 0.38 * (TAU * p * 0.5).cos(), a, z + 0.5)
    };
    for j in 0..layers {
        for i in 0..48 {
            quad(
                &mut mesh,
                [
                    point(j, i),
                    point(j, i + 1),
                    point(j + 1, i + 1),
                    point(j + 1, i),
                ],
            );
        }
    }
    let color = if twisted {
        [224, 107, 120]
    } else {
        [112, 151, 214]
    };
    Ok(vec![solid(
        &format!("{id} · sculpted FDM layer relief"),
        mesh,
        color,
        0.,
        0.56,
        1.46,
    )?])
}

fn rocks(id: &str) -> R<Vec<ProductMesh>> {
    let earth = block([0., 0., 3.], [163., 123., 6.]);
    let mut stone = Mesh::default();
    let mut mineral = Mesh::default();
    for i in 0..17 {
        let x = (i * 79 % 137) as f64 - 68.;
        let y = (i * 41 % 99) as f64 - 49.;
        let r = 5. + (i * 17 % 11) as f64;
        let h = 8. + (i * 31 % 29) as f64;
        let c = Vec3::new(x, y, 6.);
        let top = c + Vec3::new(r * 0.28, r * 0.13, h);
        let mesh = if i % 3 == 0 { &mut mineral } else { &mut stone };
        for k in 0..5 {
            let a = TAU * k as f64 / 5.;
            let b = TAU * (k + 1) as f64 / 5.;
            let lo = c + ring(r, a, 0.);
            let lo2 = c + ring(r, b, 0.);
            let hi = c + ring(r * 0.69, a + 0.16, h * 0.64);
            let hi2 = c + ring(r * 0.69, b + 0.16, h * 0.64);
            quad(mesh, [lo, lo2, hi2, hi]);
            tri(mesh, [hi, hi2, top]);
        }
    }
    Ok(vec![
        solid(
            &format!("{id} · packed earth"),
            earth,
            [99, 73, 55],
            0.,
            0.94,
            1.5,
        )?,
        solid(
            &format!("{id} · broken basalt and limestone"),
            stone,
            [117, 123, 128],
            0.,
            0.90,
            1.54,
        )?,
        solid(
            &format!("{id} · faceted violet minerals"),
            mineral,
            [104, 77, 165],
            0.,
            0.23,
            1.58,
        )?,
    ])
}

fn stands(id: &str) -> R<Vec<ProductMesh>> {
    let mut steps = Mesh::default();
    let mut seats = Mesh::default();
    for row in 0..4 {
        let z = (row + 1) as f64 * 14.;
        let y = 22. * row as f64 - 35.;
        append(
            &mut steps,
            &block([0., y, z * 0.5], [172., 22., z]),
            Vec3::new(0., 0., 0.),
        );
        for col in 0..7 {
            let x = (col as f64 - 3.) * 21.;
            append(
                &mut seats,
                &block([x, y, z + 1.8], [16., 10., 3.6]),
                Vec3::new(0., 0., 0.),
            );
            append(
                &mut seats,
                &block([x, y + 5., z + 7.], [16., 2.5, 12.]),
                Vec3::new(0., 0., 0.),
            );
        }
    }
    let cement = block([0., 0., 1.], [182., 105., 2.]);
    Ok(vec![
        solid(
            &format!("{id} · board-formed concrete"),
            steps,
            [146, 144, 135],
            0.,
            0.91,
            1.51,
        )?,
        solid(
            &format!("{id} · cast cement footing"),
            cement,
            [181, 179, 164],
            0.,
            0.88,
            1.51,
        )?,
        solid(
            &format!("{id} · molded stadium seats"),
            seats,
            [154, 72, 48],
            0.,
            0.42,
            1.49,
        )?,
    ])
}

fn lamps(id: &str) -> R<Vec<ProductMesh>> {
    let mut post = Mesh::default();
    let mut lenses = Mesh::default();
    for shift in [-40., 40.] {
        let mut m = Mesh::default();
        tube(
            &mut m,
            &[
                (3., 0.),
                (19., 0.),
                (19., 6.),
                (7., 10.),
                (5., 111.),
                (3., 111.),
            ],
            32,
        );
        append(&mut post, &m, Vec3::new(shift, 0., 0.));
        append(
            &mut post,
            &block([shift, 12., 112.], [11., 31., 6.]),
            Vec3::new(0., 0., 0.),
        );
        append(
            &mut lenses,
            &block([shift, 22., 108.], [12., 11., 2.5]),
            Vec3::new(0., 0., 0.),
        );
    }
    Ok(vec![
        solid(
            &format!("{id} · steel lamp poles"),
            post,
            [65, 70, 78],
            1.,
            0.40,
            1.5,
        )?,
        solid(
            &format!("{id} · warm lamp diffusers"),
            lenses,
            [225, 187, 115],
            0.,
            0.31,
            1.49,
        )?,
    ])
}

fn pipe(dst: &mut Mesh, a: Vec3, b: Vec3, radius: f64, sides: usize) {
    use solidcraft_geom::Vec3Geom;
    let f = (b - a)
        .normalized()
        .expect("authored pipe segment is positive length");
    let axis = if f.z.abs() < 0.8 {
        Vec3::new(0., 0., 1.)
    } else {
        Vec3::new(1., 0., 0.)
    };
    let u = f.cross(axis).normalized().expect("pipe basis");
    let v = f.cross(u);
    for i in 0..sides {
        let q = |j| {
            let a = TAU * j as f64 / sides as f64;
            (u * a.cos() + v * a.sin()) * radius
        };
        let p = q(i);
        let r = q(i + 1);
        quad(dst, [a + p, a + r, b + r, b + p]);
        tri(dst, [a, a + r, a + p]);
        tri(dst, [b, b + p, b + r]);
    }
}

fn industry(id: &str) -> R<Vec<ProductMesh>> {
    let slab = block([0., 0., 4.], [246., 152., 8.]);
    let mut silos = Mesh::default();
    let mut pipes = Mesh::default();
    let mut cat = Mesh::default();
    for (x, y, r, h) in [
        (-79., 6., 32., 112.),
        (4., 14., 27., 145.),
        (82., 21., 25., 94.),
    ] {
        let p = Vec3::new(x, y, 8.);
        let mut round = Mesh::default();
        tube(
            &mut round,
            &[
                (3., 0.),
                (r - 8., 0.),
                (r - 1., 6.),
                (r, h - 10.),
                (r - 5., h - 2.),
                (7., h + 4.),
                (3., h + 4.),
            ],
            48,
        );
        append(&mut silos, &round, p);
        for z in [24., 58., 82.] {
            let mut seam = Mesh::default();
            tube(
                &mut seam,
                &[
                    (r - 2., z),
                    (r + 0.9, z),
                    (r + 0.9, z + 2.7),
                    (r - 2., z + 2.7),
                ],
                48,
            );
            append(&mut cat, &seam, p);
        }
        pipe(
            &mut pipes,
            p + Vec3::new(0., 0., h + 3.),
            Vec3::new(x, y, h + 32.),
            4.6,
            12,
        );
        pipe(
            &mut pipes,
            Vec3::new(x, y, h + 32.),
            Vec3::new(x, -38., h + 32.),
            4.6,
            12,
        );
        pipe(
            &mut pipes,
            Vec3::new(x, -38., h + 32.),
            Vec3::new(x, -38., 57.),
            4.6,
            12,
        );
    }
    for (y, z) in [(-38., 57.), (-47., 47.), (-56., 36.)] {
        pipe(
            &mut pipes,
            Vec3::new(-109., y, z),
            Vec3::new(110., y, z),
            4.,
            16,
        );
        for x in [-96., -34., 25., 86.] {
            pipe(
                &mut cat,
                Vec3::new(x, y, z),
                Vec3::new(x + 3.3, y, z),
                6.1,
                14,
            );
            pipe(
                &mut cat,
                Vec3::new(x, -49., 8.),
                Vec3::new(x, -49., z),
                2.2,
                8,
            );
        }
    }
    let deck = block([0., 58., 70.], [212., 20., 4.]);
    append(&mut cat, &deck, Vec3::new(0., 0., 0.));
    for x in [-100., -60., -20., 20., 60., 100.] {
        pipe(
            &mut cat,
            Vec3::new(x, 65., 8.),
            Vec3::new(x, 65., 89.),
            2.,
            8,
        );
    }
    for z in [79., 89.] {
        pipe(
            &mut cat,
            Vec3::new(-103., 65., z),
            Vec3::new(103., 65., z),
            2.,
            8,
        );
    }
    let mut ladder = Mesh::default();
    for x in [87., 101.] {
        pipe(
            &mut ladder,
            Vec3::new(x, 71., 8.),
            Vec3::new(x, 71., 70.),
            1.8,
            8,
        );
    }
    for z in (14..70).step_by(6) {
        pipe(
            &mut ladder,
            Vec3::new(87., 71., z as f64),
            Vec3::new(101., 71., z as f64),
            1.2,
            8,
        );
    }
    append(&mut cat, &ladder, Vec3::new(0., 0., 0.));
    Ok(vec![
        solid(
            &format!("{id} · concrete apron"),
            slab,
            [122, 125, 124],
            0.,
            0.91,
            1.51,
        )?,
        solid(
            &format!("{id} · stainless tanks"),
            silos,
            [162, 176, 178],
            1.,
            0.31,
            1.5,
        )?,
        solid(
            &format!("{id} · copper pipe and elbows"),
            pipes,
            [178, 93, 55],
            1.,
            0.34,
            1.5,
        )?,
        solid(
            &format!("{id} · flanges valves ladder and catwalk"),
            cat,
            [95, 122, 133],
            1.,
            0.44,
            1.5,
        )?,
    ])
}

type Point2 = (f64, f64);

fn edge(a: Point2, b: Point2, c: Point2) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

fn rounded_outline(p: &[Point2], steps: usize) -> Vec<Point2> {
    let mut outline = Vec::with_capacity(p.len() * steps);
    for i in 0..p.len() {
        let n = p.len();
        let a = p[(i + n - 1) % n];
        let b = p[i];
        let c = p[(i + 1) % n];
        let d = p[(i + 2) % n];
        for j in 0..steps {
            let t = j as f64 / steps as f64;
            let smooth = |a: f64, b: f64, c: f64, d: f64| {
                0.5 * (2. * b
                    + (-a + c) * t
                    + (2. * a - 5. * b + 4. * c - d) * t * t
                    + (-a + 3. * b - 3. * c + d) * t * t * t)
            };
            outline.push((smooth(a.0, b.0, c.0, d.0), smooth(a.1, b.1, c.1, d.1)));
        }
    }
    outline
}

/// Triangulate the concave horns rather than closing them by a fan. Refuse
/// a bad outline rather than silently painting over its cutaways.
fn outline_triangles(points: &[Point2]) -> R<Vec<[usize; 3]>> {
    if points.len() < 3 {
        return Err("missing guitar body outline".into());
    }
    let area = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a.0 * b.1 - a.1 * b.0)
        .sum::<f64>();
    if area.abs() < 1e-8 {
        return Err("flat guitar outline".into());
    }
    let orientation = area.signum();
    let mut left: Vec<_> = (0..points.len()).collect();
    let mut tris = Vec::with_capacity(points.len() - 2);
    while left.len() > 3 {
        let ear = (0..left.len()).find_map(|i| {
            let a = left[(i + left.len() - 1) % left.len()];
            let b = left[i];
            let c = left[(i + 1) % left.len()];
            let p = points[a];
            let q = points[b];
            let r = points[c];
            if orientation * edge(p, q, r) <= 1e-8 {
                return None;
            }
            let covered = left.iter().copied().any(|k| {
                k != a
                    && k != b
                    && k != c
                    && [(p, q), (q, r), (r, p)]
                        .iter()
                        .all(|&(x, y)| orientation * edge(x, y, points[k]) >= -1e-9)
            });
            (!covered).then_some((i, [a, b, c]))
        });
        let Some((i, tri)) = ear else {
            return Err("guitar outline is not a simple polygon".into());
        };
        left.remove(i);
        tris.push(tri);
    }
    tris.push([left[0], left[1], left[2]]);
    if orientation < 0. {
        for t in &mut tris {
            t.swap(1, 2);
        }
    }
    Ok(tris)
}

fn guitarist(id: &str) -> R<Vec<ProductMesh>> {
    let mut robot = Mesh::default();
    let mut joints = Mesh::default();
    let mut eyes = Mesh::default();
    let mut body = Mesh::default();
    let mut neck = Mesh::default();
    let mut metal = Mesh::default();
    let tray = block([0., 0., 3.], [116., 97., 6.]);
    append(
        &mut robot,
        &block([0., 0., 83.], [42., 26., 44.]),
        Vec3::new(0., 0., 0.),
    );
    let mut head = Mesh::default();
    tube(
        &mut head,
        &[
            (2., 107.),
            (15., 108.),
            (23., 117.),
            (26., 127.),
            (24., 138.),
            (18., 145.),
            (9., 149.),
            (2., 149.),
        ],
        48,
    );
    append(&mut robot, &head, Vec3::new(-4., -1., 0.));
    append(
        &mut robot,
        &block([-4., -17., 117.], [29., 14., 12.]),
        Vec3::new(0., 0., 0.),
    );
    for (x, z, r) in [(-15., 131., 8.), (8., 135., 5.6)] {
        pipe(
            &mut eyes,
            Vec3::new(x, -20., z),
            Vec3::new(x, -27., z),
            r,
            20,
        );
        pipe(
            &mut joints,
            Vec3::new(x + 1.6, -27., z + 0.5),
            Vec3::new(x + 1.6, -28., z + 0.5),
            r * 0.39,
            14,
        );
    }
    for (x, y) in [(-22., 13.), (28., -4.)] {
        append(
            &mut robot,
            &block([x, y - 8., 11.], [26., 34., 10.]),
            Vec3::new(0., 0., 0.),
        );
        let knee = Vec3::new(x, y, 38.);
        pipe(&mut joints, Vec3::new(x, y, 16.), knee, 5.4, 14);
        pipe(&mut robot, knee, Vec3::new(x * 0.55, 0., 65.), 6.5, 16);
        pipe(
            &mut joints,
            knee + Vec3::new(0., -6., 0.),
            knee + Vec3::new(0., 6., 0.),
            8.,
            16,
        );
    }
    // Local instrument plane, tilted diagonally across the torso.
    let g = |u: f64, v: f64, y: f64| {
        Vec3::new(-10. + u * 0.88 - v * 0.475, y, 71. + u * 0.475 + v * 0.88)
    };
    let outline = [
        (-38., -14.),
        (-26., -23.),
        (-9., -21.),
        (7., -17.),
        (23., -21.),
        (29., -13.),
        (15., -8.),
        (16., 8.),
        (29., 16.),
        (24., 26.),
        (10., 19.),
        (-1., 18.),
        (-13., 24.),
        (-29., 23.),
        (-39., 13.),
    ];
    let mut binding = Mesh::default();
    let curve = rounded_outline(&outline, 6);
    let faces = outline_triangles(&curve)?;
    let rings = [
        (0.94, -30.),
        (0.994, -28.8),
        (1., -27.9),
        (1., -20.2),
        (0.96, -19.),
    ];
    let p = |i: usize, (scale, y): (f64, f64)| {
        let (u, v) = curve[i % curve.len()];
        g(-7. + (u + 7.) * scale, v * scale, y)
    };
    for ((j, &a), &b) in rings.iter().enumerate().zip(rings.iter().skip(1)) {
        let mesh = if j == 1 { &mut binding } else { &mut body };
        for i in 0..curve.len() {
            quad(mesh, [p(i, a), p(i, b), p(i + 1, b), p(i + 1, a)]);
        }
    }
    for [a, b, c] in faces {
        tri(&mut body, [p(a, rings[0]), p(b, rings[0]), p(c, rings[0])]);
        tri(&mut body, [p(a, rings[4]), p(c, rings[4]), p(b, rings[4])]);
    }
    let mut pickguard = Mesh::default();
    let guard = [
        (-15., 8.),
        (8., 6.5),
        (16., 12.),
        (8., 16.),
        (-3., 17.),
        (-14., 13.),
    ];
    for [a, b, c] in outline_triangles(&guard)? {
        let q = |i: usize| g(guard[i].0, guard[i].1, -30.25);
        tri(&mut pickguard, [q(a), q(b), q(c)]);
    }
    let flat = |m: &mut Mesh, u: f64, w: f64, v: f64, h: f64, y| {
        quad(
            m,
            [
                g(u, v, y),
                g(u + w, v, y),
                g(u + w, v + h, y),
                g(u, v + h, y),
            ],
        );
    };
    flat(&mut neck, 11., 81., -7.5, 15., -29.8);
    flat(&mut neck, 90., 18., -9.5, 19., -29.8);
    for i in 1..=20 {
        let u = -22. + 112. * 2_f64.powf(-(i as f64) / 12.);
        pipe(&mut metal, g(u, -7.2, -30.4), g(u, 7.2, -30.4), 0.38, 7);
    }
    for v in [-5., -3., -1., 1., 3., 5.] {
        pipe(
            &mut metal,
            g(-22., v, -31.2),
            g(101., v * 0.8, -31.2),
            0.095 + (v + 5.) * 0.010,
            6,
        );
    }
    for (u, v) in [(-19., -9.), (-7., -8.), (4., -7.), (-8., 13.), (1., 14.)] {
        flat(&mut joints, u, 5., v, if v < 0. { 15. } else { 4. }, -30.8);
    }
    for i in 0..6 {
        let u = 93. + 4. * (i / 2) as f64;
        let v = if i % 2 == 0 { -9. } else { 9. };
        pipe(&mut metal, g(u, v, -29.), g(u, v * 1.35, -29.), 1.65, 8);
    }
    for (shoulder, elbow, hand) in [
        (
            Vec3::new(21., 0., 99.),
            Vec3::new(47., -7., 104.),
            g(67., -3., -18.),
        ),
        (
            Vec3::new(-23., 0., 96.),
            Vec3::new(-43., -19., 76.),
            g(-6., 1., -37.),
        ),
    ] {
        pipe(&mut robot, shoulder, elbow, 5.6, 13);
        pipe(&mut joints, elbow, hand, 4.7, 13);
        for i in 0..4 {
            let d = Vec3::new(i as f64 * 2.7 - 4., -3., 2.);
            pipe(
                &mut joints,
                hand + d,
                hand + d + Vec3::new(1., 0., -5.),
                1.4,
                8,
            );
        }
    }
    Ok(vec![
        solid(
            &format!("{id} · cream edge binding"),
            binding,
            [229, 208, 156],
            0.,
            0.39,
            1.48,
        )?,
        coat(
            solid(
                &format!("{id} · midnight pearloid pickguard"),
                pickguard,
                [44, 51, 63],
                0.,
                0.37,
                1.48,
            )?,
            0.40,
            0.22,
        )?,
        solid(
            &format!("{id} · cement stage"),
            tray,
            [111, 110, 102],
            0.,
            0.92,
            1.5,
        )?,
        coat(
            solid(
                &format!("{id} · enamel robot chassis"),
                robot,
                [84, 160, 169],
                0.,
                0.32,
                1.49,
            )?,
            0.55,
            0.18,
        )?,
        solid(
            &format!("{id} · black joints hands and pickup covers"),
            joints,
            [29, 35, 41],
            0.,
            0.49,
            1.5,
        )?,
        solid(
            &format!("{id} · mismatched ivory eyes"),
            eyes,
            [237, 219, 169],
            0.,
            0.31,
            1.5,
        )?,
        coat(
            solid(
                &format!("{id} · candy-red guitar"),
                body,
                [175, 31, 45],
                0.,
                0.28,
                1.49,
            )?,
            0.87,
            0.15,
        )?,
        solid(
            &format!("{id} · satin maple fingerboard"),
            neck,
            [196, 143, 84],
            0.,
            0.43,
            1.49,
        )?,
        solid(
            &format!("{id} · six strings frets and tuners"),
            metal,
            [199, 220, 231],
            1.,
            0.23,
            1.5,
        )?,
    ])
}

fn direction_marker(id: &str) -> R<Vec<ProductMesh>> {
    let mut support = Mesh::default();
    for x in [-26., 26.] {
        pipe(
            &mut support,
            Vec3::new(x, 0., 0.),
            Vec3::new(x, 0., 35.),
            2.2,
            12,
        );
        append(
            &mut support,
            &block([x, 0., 2.], [10., 12., 4.]),
            Vec3::new(0., 0., 0.),
        );
    }
    append(
        &mut support,
        &block([0., 0., 32.], [69., 4., 22.]),
        Vec3::new(0., 0., 0.),
    );
    let mut arrow = Mesh::default();
    let pt = |x, z| Vec3::new(x, -2.06, z);
    quad(
        &mut arrow,
        [pt(-26., 29.), pt(9., 29.), pt(9., 34.), pt(-26., 34.)],
    );
    tri(&mut arrow, [pt(9., 25.), pt(26., 31.5), pt(9., 38.)]);
    for z in [24., 40.] {
        quad(
            &mut arrow,
            [pt(-30., z), pt(-22., z), pt(-22., z + 1.), pt(-30., z + 1.)],
        );
    }
    Ok(vec![
        solid(
            &format!("{id} · service wayfinding plaque"),
            support,
            [40, 55, 67],
            0.,
            0.68,
            1.49,
        )?,
        solid(
            &format!("{id} · amber and ivory sign face"),
            arrow,
            [232, 169, 74],
            0.,
            0.49,
            1.50,
        )?,
    ])
}

pub(super) fn scatter_materials(
    wood: &[(f64, f64, f64, u32)], trees: &[(f64, f64, f64, u32)],
) -> R<(Vec<ProductMesh>, Vec<ProductMesh>)> {
    Ok((gallery_wood_scatter::scattered(wood)?, gallery_forest::scattered(trees)?))
}

pub(super) fn build_at(kind: &str, id: &str, phase: f64) -> R<Vec<ProductMesh>> {
    if kind == "crane" {
        return gallery_crane::crane(id, phase);
    }
    build(kind, id)
}

pub(super) fn build(kind: &str, id: &str) -> R<Vec<ProductMesh>> {
    match kind {
        "oak" => wood(id, true),
        "walnut" => wood(id, false),
        "wood_exhibit" => gallery_wood_detail::detail(id),
        "pit_story" => gallery_track_story::pit_incident(id),
        "wood_scraps" => gallery_wood_scatter::scraps(id),
        "rock_faces" => gallery_rock_faces::relief(id),
        "forest" => gallery_forest::trees(id),
        "magi" => gallery_magi::procession(id),
        "les_paul" => gallery_les_paul::guitar(id),
        "pit" => gallery_pit::pit(id),
        "audience" => gallery_pit::audience(id),
        "sign" => direction_marker(id),
        "crane" => gallery_crane::crane(id, 0.35),
        "plastic" => plastic(id),
        "tires" => tires(id, 4),
        "tires_low" => tires(id, 2),
        "fdm" => print(id, true),
        "fdm_low" => print(id, false),
        "rocks" => rocks(id),
        "stands" => stands(id),
        "lamps" => lamps(id),
        "industry" | "industry_detail" => {
            let mut meshes = industry(id)?;
            meshes.extend(gallery_industry_detail::detail(id)?);
            if kind == "industry" {
                for part in &mut meshes {
                    for p in &mut std::sync::Arc::make_mut(&mut part.mesh).positions {
                        p.y -= 15.;
                    }
                }
                meshes.extend(gallery_industry_campus::campus(id)?);
                meshes.extend(gallery_industry_network::network(id)?);
            }
            Ok(meshes)
        }
        "robot" => {
            let mut meshes = gallery_humanoid::humanoid(id)?;
            let instrument = gallery_les_paul::guitar(id)?;
            if let Some((a, b)) = gallery_contact_check::first_intersection(&meshes, &instrument) {
                return Err(format!("invalid guitar grip: {a} intersects {b}").into());
            }
            meshes.extend(instrument);
            meshes.push(solid(
                &format!("{id} · warm cast stage"),
                block([0., 0., 3.], [124., 102., 6.]),
                [112, 106, 94],
                0.,
                0.88,
                1.52,
            )?);
            Ok(meshes)
        }
        "robot_chibi" => {
            let mut meshes = guitarist(id)?;
            meshes.extend(gallery_guitar_detail::detail(id)?);
            Ok(meshes)
        }
        _ => Err("unknown perimeter gallery type".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn all_new_perimeter_props_fit_the_opaque_preview_closures() {
        for kind in [
            "oak",
            "walnut",
            "wood_exhibit",
            "wood_scraps",
            "wood_scraps",
            "pit",
            "audience",
            "sign",
            "crane",
            "rock_faces",
            "forest",
            "magi",
            "les_paul",
            "plastic",
            "tires",
            "tires_low",
            "fdm",
            "fdm_low",
            "rocks",
            "stands",
            "lamps",
            "industry",
            "robot",
        ] {
            let parts = build(kind, kind).unwrap();
            let mut labels = BTreeSet::new();
            for p in &parts {
                assert!(labels.insert(&p.name));
                assert!(p.transmission.is_none() && p.opacity == 1.);
                let s = p.surface.unwrap();
                assert!(
                    matches!(s.metallic(), 0. | 1.),
                    "unsupported metal mix for {}: {}",
                    p.name,
                    s.metallic()
                );
                assert!(s.clear_coat().is_none() || s.metallic() == 0.);
                assert!(!p.mesh.triangles.is_empty());
                assert_eq!(p.mesh.positions.len(), p.mesh.normals.len());
                assert!(p.mesh.positions.iter().all(|v| {
                    [v.x, v.y, v.z]
                        .into_iter()
                        .all(|k| k.is_finite() && k.abs() < 500.)
                }));
            }
        }
    }

    #[test]
    fn concave_cutaway_preserves_area_and_faces() {
        let p = [
            (-2., -2.),
            (2., -2.),
            (2., -0.8),
            (0., -0.5),
            (0., 0.5),
            (2., 0.8),
            (2., 2.),
            (-2., 2.),
        ];
        let triangles = outline_triangles(&p).unwrap();
        let actual: f64 = triangles
            .iter()
            .map(|&[a, b, c]| edge(p[a], p[b], p[c]))
            .sum();
        let expected: f64 = p
            .iter()
            .zip(p.iter().cycle().skip(1))
            .map(|(a, b)| a.0 * b.1 - a.1 * b.0)
            .sum();
        assert_eq!(triangles.len(), p.len() - 2);
        assert!(
            triangles
                .iter()
                .all(|&[a, b, c]| edge(p[a], p[b], p[c]) > 0.)
        );
        assert!((actual - expected).abs() < 1e-10);
    }

    #[test]
    fn detailed_hero_parts_are_distinct_and_not_baked_images() {
        let robot = build("robot", "Solo").unwrap();
        assert!(robot.len() >= 9);
        let strings = robot
            .iter()
            .find(|p| p.name.contains("six strings"))
            .unwrap();
        assert!(strings.mesh.triangles.len() >= 250);
        let industry = build("industry", "Pipeworks").unwrap();
        assert!(industry.len() >= 25);
        assert!(
            industry
                .iter()
                .find(|p| p.name.contains("pipe and elbows"))
                .unwrap()
                .mesh
                .triangles
                .len()
                >= 300
        );
    }
}
