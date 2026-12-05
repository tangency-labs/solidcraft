//! Original open-front rally service room (mm), no licensed assets.
use super::{R, append, block, coat, pipe, quad, solid};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;
use std::f64::consts::TAU;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}
fn b(m: &mut Mesh, x: f64, y: f64, z: f64, dx: f64, dy: f64, dz: f64) {
    append(m, &block([x, y, z], [dx, dy, dz]), v(0., 0., 0.));
}
fn p(m: &mut Mesh, a: [f64; 3], b: [f64; 3], r: f64, n: usize) {
    pipe(m, v(a[0], a[1], a[2]), v(b[0], b[1], b[2]), r, n);
}

// Paired axial circular surfaces, local axis +Y, 20 tread blocks keeping
// the rim, rubber and bolts separate material geometry.
fn spare(tire: &mut Mesh, steel: &mut Mesh, x: f64, y: f64, z: f64, r: f64) {
    let point = |rad: f64, t: f64, w: f64| v(x + rad * t.cos(), y + w, z + rad * t.sin());
    let profile = [
        (r - 2., -4.3),
        (r - 0.8, -3.9),
        (r, -2.8),
        (r, 2.8),
        (r - 0.8, 3.9),
        (r - 2., 4.3),
        (r * 0.59, 3.3),
        (r * 0.59, -3.3),
    ];
    for j in 0..profile.len() {
        let (r0, w0) = profile[j];
        let (r1, w1) = profile[(j + 1) % profile.len()];
        for i in 0..24 {
            let a = TAU * i as f64 / 24.;
            let c = TAU * (i + 1) as f64 / 24.;
            quad(
                tire,
                [
                    point(r0, a, w0),
                    point(r1, a, w1),
                    point(r1, c, w1),
                    point(r0, c, w0),
                ],
            );
        }
    }
    for i in 0..20 {
        let a = TAU * i as f64 / 20.;
        let c = a + 0.17;
        quad(
            tire,
            [
                point(r + 0.25, a, -2.62),
                point(r + 0.25, c, -2.28),
                point(r + 0.25, c, 2.38),
                point(r + 0.25, a, 2.72),
            ],
        );
    }
    p(steel, [x, y - 4., z], [x, y + 3.1, z], r * 0.59, 24);
    p(steel, [x, y - 4., z], [x, y - 5.3, z], r * 0.24, 10);
    for i in 0..5 {
        let a = TAU * i as f64 / 5.;
        let q = point(r * 0.39, a, -4.);
        pipe(steel, q, q - v(0., 0.75, 0.), 0.69, 8);
    }
}

pub(super) fn pit(id: &str) -> R<Vec<ProductMesh>> {
    let (
        mut slab,
        mut frame,
        mut roof,
        mut caution,
        mut steel,
        mut dark,
        mut toolbox,
        mut hoses,
        mut enamel,
    ) = (
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
    );
    // Below-ground volume uses a thin continuous subfloor and separately
    // delimited elevated banks, preserving a genuinely recessed open trench.
    b(&mut slab, 0., 0., 1.5, 188., 128., 3.);
    b(&mut slab, -58.1, 0., 6.15, 71.8, 127.6, 6.1);
    b(&mut slab, 58.1, 0., 6.15, 71.8, 127.6, 6.1);
    b(&mut slab, 0., 48., 6.15, 43.8, 31.6, 6.1);
    b(&mut slab, 0., -52., 6.15, 43.8, 23.6, 6.1);
    for i in 0..4 {
        let y = 28. - i as f64 * 3.1;
        b(
            &mut frame,
            0.,
            y,
            3.73 + (3 - i) as f64 * 0.50,
            36.3,
            2.72,
            1.35,
        );
    }
    for x in [-22.85_f64, 22.85] {
        b(&mut steel, x, -3.5, 9.42, 1.8, 73., 0.42);
        for i in 0..13 {
            let x = x.signum() * 25.2;
            let y = -37. + i as f64 * 5.35;
            let h = if i % 2 == 0 { 0.15 } else { -0.15 };
            quad(
                &mut caution,
                [
                    v(x - 2.85, y, 9.24),
                    v(x + 2.85, y + h, 9.24),
                    v(x + 2.85, y + h + 2.67, 9.24),
                    v(x - 2.85, y + 2.67, 9.24),
                ],
            );
        }
    }
    // Portal and rear ribs; the entire -Y face is open.
    for y in [-54., 9., 57.] {
        let z = 94. + (y + 54.) * 0.092;
        for x in [-89., 89.] {
            b(&mut frame, x, y, (z + 9.4) / 2., 4.4, 4.4, z - 9.4);
            b(&mut steel, x, y, 10.43, 8.3, 8.3, 2.04);
        }
        p(&mut frame, [-89., y, z], [89., y, z], 2.65, 8);
        for x in [-89., 89.] {
            p(&mut steel, [x, y, z - 15.], [x * 0.85, y, z - 0.7], 1.28, 7);
        }
    }
    // Panel bank ends before the portal; generous daylight along the front.
    b(&mut enamel, 0., 62., 47., 175., 2.2, 75.);
    for x in [-75., -51., -27., -3., 21., 45., 69.] {
        b(&mut frame, x, 60.65, 47., 0.95, 0.65, 74.);
    }
    // Standing seams add depth to the orange/red canopy instead of a decal.
    for i in 0..21 {
        let x = -93. + i as f64 * 8.9;
        let rise = if i % 2 == 0 { 0.46 } else { 0.0 };
        quad(
            &mut roof,
            [
                v(x, -59., 94.5 + rise),
                v(x + 8.64, -59., 94.5 + rise),
                v(x + 8.64, 63., 106.1 + rise),
                v(x, 63., 106.1 + rise),
            ],
        );
        p(&mut frame, [x, -59., 94.94], [x, 63., 106.54], 0.47, 6);
    }
    b(&mut roof, 0., -59.7, 93.6, 184., 2.2, 3.1);
    // Warm grey worktop, under-bench drawers, peg rail and open vise jaws.
    b(&mut steel, -50., 45., 35.5, 64., 24., 2.9);
    for x in [-78., -24.] {
        for y in [36., 54.] {
            b(&mut frame, x, y, 21.5, 3.5, 3.5, 24.);
        }
    }
    b(&mut toolbox, -60., 46., 21.8, 25., 20., 23.7);
    for i in 0..4 {
        b(
            &mut steel,
            -60.,
            35.34,
            13. + i as f64 * 5.2,
            18.3,
            1.21,
            0.83,
        );
    }
    for x in [-27., -22.] {
        b(&mut steel, x, 39., 40.1, 2.4, 10.3, 6.2);
    }
    b(&mut toolbox, -25., 42., 36.8, 12., 11., 2.3);
    b(&mut dark, -50., 59.8, 55., 62., 1.25, 22.);
    for i in 0..8 {
        let x = -76. + i as f64 * 7.4;
        let z = 45.1 + (i % 3) as f64 * 2.7;
        p(&mut steel, [x, 58.7, z], [x + 2.0, 58.7, z + 12.6], 0.82, 7);
        p(
            &mut toolbox,
            [x + 2.0, 58.7, z + 9.2],
            [x + 2.6, 58.7, z + 14.],
            1.43,
            7,
        );
    }
    // Low mobile jack on the left carries a bright hydraulic cylinder.
    b(&mut toolbox, -43., -15., 11.5, 21., 12., 4.3);
    p(&mut steel, [-35., -15., 13.], [-43., -15., 22.], 1.55, 9);
    p(&mut frame, [-50., -15., 13.3], [-59., -15., 34.5], 0.98, 9);
    for x in [-50., -37.] {
        p(&mut dark, [x, -22.3, 11.3], [x, -8.2, 11.3], 2.08, 9);
    }

    spare(&mut dark, &mut steel, 59., 31., 23.5, 13.4);
    spare(&mut dark, &mut steel, 75., 39.5, 22., 12.5);
    // Service reel on the right, and black/blue air hose wound in rings.
    p(&mut steel, [59., 56., 49.], [59., 60., 49.], 5.4, 18);
    for j in 0..4 {
        let r = 7.6 + j as f64 * 1.1;
        for i in 0..28 {
            let a = TAU * i as f64 / 28.;
            let b = TAU * (i + 1) as f64 / 28.;
            pipe(
                &mut hoses,
                v(59. + r * a.cos(), 55. - j as f64 * 0.4, 49. + r * a.sin()),
                v(59. + r * b.cos(), 55. - j as f64 * 0.4, 49. + r * b.sin()),
                0.65,
                6,
            );
        }
    }
    p(&mut hoses, [68.4, 53.8, 44.], [68.9, 53.7, 30.], 0.70, 8);
    // Tire marks are individual elongated tread imprints, not painted stripes.
    for x in [-67., 49.] {
        for i in 0..9 {
            for j in [-1., 1.] {
                let y = -53. + i as f64 * 4.74;
                let x = x + j * 2.9;
                quad(
                    &mut dark,
                    [
                        v(x - 1.42, y - 0.55, 9.26),
                        v(x + 1.42, y + 0.35, 9.26),
                        v(x + 1.42, y + 1.23, 9.26),
                        v(x - 1.42, y + 0.33, 9.26),
                    ],
                );
            }
        }
    }

    Ok(vec![
        solid(
            &format!("{id} · segmented concrete maintenance trench"),
            slab,
            [115, 115, 107],
            0.,
            0.86,
            1.48,
        )?,
        solid(
            &format!("{id} · graphite structural portals steps and legs"),
            frame,
            [62, 62, 60],
            0.,
            0.55,
            1.49,
        )?,
        coat(
            solid(
                &format!("{id} · burnt-orange standing seam awning"),
                roof,
                [186, 74, 40],
                0.,
                0.42,
                1.5,
            )?,
            0.28,
            0.34,
        )?,
        solid(
            &format!("{id} · yellow warning tread"),
            caution,
            [235, 176, 48],
            0.,
            0.62,
            1.49,
        )?,
        solid(
            &format!("{id} · workshop steel vise spanners and rim hardware"),
            steel,
            [153, 166, 169],
            1.,
            0.44,
            1.5,
        )?,
        solid(
            &format!("{id} · tire rubber pad and tread prints"),
            dark,
            [42, 40, 36],
            0.,
            0.70,
            1.5,
        )?,
        coat(
            solid(
                &format!("{id} · vermilion tool chest and jack"),
                toolbox,
                [189, 51, 40],
                0.,
                0.38,
                1.49,
            )?,
            0.45,
            0.23,
        )?,
        solid(
            &format!("{id} · insulated blue service hoses"),
            hoses,
            [52, 94, 104],
            0.,
            0.49,
            1.49,
        )?,
        solid(
            &format!("{id} · pale rear liner"),
            enamel,
            [179, 170, 144],
            0.,
            0.66,
            1.49,
        )?,
    ])
}

pub(super) fn audience(id: &str) -> R<Vec<ProductMesh>> {
    let (mut shell, mut second, mut accent, mut metal, mut eyes) = (
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
    );
    for (i, x) in [-18., 18.].into_iter().enumerate() {
        let z = i as f64 * 4.;
        let paint = if i == 0 { &mut shell } else { &mut second };
        for k in [-4., 4.] {
            b(paint, x + k, 0., 2.5, 6.1, 9.4, 5.);
            p(
                &mut metal,
                [x + k, 0., 4.],
                [x + k * 0.7, 0., 16.8 + z],
                1.26,
                9,
            );
        }
        b(paint, x, 0., 22. + z, 13., 8.6, 14.);
        b(paint, x + 0.45, 0., 34.2 + z, 10.6, 8.4, 9.7);
        for k in [-2.7, 2.7] {
            p(
                &mut eyes,
                [x + k, -4.18, 34.8 + z],
                [x + k, -5.34, 34.8 + z],
                1.64,
                12,
            );
        }
        p(
            &mut metal,
            [x - 6., 0., 26. + z],
            [x - 11.2, -2.1, 19.5 + z],
            1.28,
            9,
        );
        p(
            &mut metal,
            [x + 6., 0., 26. + z],
            [x + 9.5, -4.5, 31. + z],
            1.28,
            9,
        );
        p(
            &mut metal,
            [x + 9.5, -4.5, 24. + z],
            [x + 9.5, -4.5, 47. + z],
            0.58,
            8,
        );
        for j in 0..5 {
            let a = j as f64 * 2.64;
            let b = (j + 1) as f64 * 2.64;
            let y = |u: f64| -4.5 - (u * 0.39).sin() * 1.04;
            quad(
                &mut accent,
                [
                    v(x + 9.5 + a, y(a), 47. + z),
                    v(x + 9.5 + b, y(b), 47. + z),
                    v(x + 9.5 + b, y(b), 40. + z),
                    v(x + 9.5 + a, y(a), 40. + z),
                ],
            );
            quad(
                &mut accent,
                [
                    v(x + 9.5 + a, y(a) + 0.06, 47. + z),
                    v(x + 9.5 + a, y(a) + 0.06, 40. + z),
                    v(x + 9.5 + b, y(b) + 0.06, 40. + z),
                    v(x + 9.5 + b, y(b) + 0.06, 47. + z),
                ],
            );
        }
    }
    Ok(vec![
        solid(
            &format!("{id} · mint rally spectator"),
            shell,
            [98, 154, 141],
            0.,
            0.45,
            1.49,
        )?,
        solid(
            &format!("{id} · amber rally spectator"),
            second,
            [219, 156, 76],
            0.,
            0.43,
            1.49,
        )?,
        solid(
            &format!("{id} · vermilion unbranded flags"),
            accent,
            [218, 72, 49],
            0.,
            0.65,
            1.49,
        )?,
        solid(
            &format!("{id} · spectator hinges and flagpoles"),
            metal,
            [136, 146, 153],
            1.,
            0.40,
            1.5,
        )?,
        solid(
            &format!("{id} · warm cream robot lenses"),
            eyes,
            [242, 215, 164],
            0.,
            0.35,
            1.49,
        )?,
    ])
}
