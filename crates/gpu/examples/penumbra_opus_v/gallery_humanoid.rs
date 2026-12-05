//! Original generic contemporary humanoid in a fretting and picking pose.
//! Scale/appearance are stylized; this is not a branded or homologated replica.
use super::{R, append, block, coat, pipe, quad, solid, tri};
use solidcraft_geom::{Mesh, Vec3Geom};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;
use std::f64::consts::TAU;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}
fn p(m: &mut Mesh, a: Vec3, b: Vec3, r: f64, n: usize) {
    pipe(m, a, b, r, n);
}
fn b(m: &mut Mesh, c: [f64; 3], d: [f64; 3]) {
    append(m, &block(c, d), v(0., 0., 0.));
}

/// Covered joint shells, linearly profiled along their actual flexion axis.
/// Positive elliptical radii avoid pole-degenerate triangles.
fn fairing(m: &mut Mesh, a: Vec3, b: Vec3, axis: Vec3, rings: &[(f64, f64, f64)], sides: usize) {
    let f = (b - a).normalized().expect("nonzero fairing axis");
    let u = f.cross(axis).normalized().expect("fairing basis");
    let w = f.cross(u);
    let at = |q: usize, i: usize| {
        let (t, r0, r1) = rings[q];
        let angle = TAU * (i % sides) as f64 / sides as f64;
        (a + (b - a) * t) + u * (r0 * angle.cos()) + w * (r1 * angle.sin())
    };
    for i in 0..sides {
        for q in 0..rings.len() - 1 {
            quad(m, [at(q, i), at(q, i + 1), at(q + 1, i + 1), at(q + 1, i)]);
        }
        let q = rings.len() - 1;
        tri(m, [a + (b - a) * rings[0].0, at(0, i + 1), at(0, i)]);
        tri(m, [a + (b - a) * rings[q].0, at(q, i), at(q, i + 1)]);
    }
}
use super::gallery_les_paul::guitar_point as g;

fn limb(dst: &mut Mesh, a: Vec3, b: Vec3, width: f64, thickness: f64) {
    fairing(
        dst,
        a,
        b,
        v(0., 1., 0.),
        &[
            (0.10, width * 0.66, thickness * 0.76),
            (0.22, width, thickness),
            (0.72, width * 0.88, thickness * 0.89),
            (0.90, width * 0.60, thickness * 0.66),
        ],
        16,
    );
}
fn hinge(dark: &mut Mesh, steel: &mut Mesh, c: Vec3, r: f64, s: f64) {
    p(dark, c - v(s, 0., 0.), c + v(s, 0., 0.), r, 16);
    for a in [-1., 1.] {
        let q = c + v(a * s, 0., 0.);
        p(steel, q, q + v(a * 0.75, 0., 0.), r * 0.69, 12);
        p(
            steel,
            q + v(a * 0.75, 0., 0.),
            q + v(a * 1.03, 0., 0.),
            r * 0.22,
            8,
        );
    }
}
fn actuator(steel: &mut Mesh, dark: &mut Mesh, a: Vec3, b: Vec3, r: f64) {
    let v = b - a;
    p(dark, a, a + v * 0.61, r, 9);
    p(steel, a + v * 0.51, b, r * 0.46, 8);
}

pub(super) fn humanoid(id: &str) -> R<Vec<ProductMesh>> {
    let (mut shell, mut dark, mut steel, mut visor, mut gasket, mut leds, mut wire, mut soles) = (
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
    );
    // Compact vertical spine, recessed hip chassis, tapered rib cage.
    p(&mut steel, v(0., 1.5, 73.), v(0., 1.5, 104.), 3.42, 16);
    fairing(
        &mut dark,
        v(0., 1., 63.),
        v(0., 1., 83.),
        v(1., 0., 0.),
        &[
            (0., 5.8, 12.4),
            (0.24, 8.2, 15.2),
            (0.69, 8.7, 15.9),
            (1., 6.0, 12.7),
        ],
        26,
    );
    fairing(
        &mut shell,
        v(0., 0.5, 81.),
        v(0., 1.6, 119.),
        v(1., 0., 0.),
        &[
            (0., 7.1, 10.3),
            (0.14, 9.3, 12.9),
            (0.51, 12.1, 17.2),
            (0.75, 11.3, 19.1),
            (0.90, 9.8, 14.4),
            (1., 6.3, 7.3),
        ],
        32,
    );
    fairing(
        &mut gasket,
        v(0., 1.65, 79.8),
        v(0., 1.65, 84.),
        v(1., 0., 0.),
        &[
            (0., 7.95, 12.75),
            (0.24, 8.25, 12.95),
            (0.80, 8.30, 13.2),
            (1., 7.90, 12.8),
        ],
        22,
    );
    // Outer vertical breastplate seam and two recessed chest status LEDs.
    for sign in [-1., 1.] {
        p(
            &mut dark,
            v(sign * 10.8, -8.7, 90.),
            v(sign * 13.9, -8.9, 106.),
            0.63,
            8,
        );
        p(
            &mut leds,
            v(sign * 3.1, -11.57, 105.5),
            v(sign * 5.7, -11.3, 105.5),
            0.46,
            9,
        );
        let x = sign * 9.0;
        for i in 0..4 {
            p(
                &mut dark,
                v(x + sign * i as f64 * 1.45, -8.1, 88.9),
                v(x + sign * i as f64 * 1.45, -8.4, 92.4),
                0.42,
                8,
            );
        }
    }
    p(&mut steel, v(0., 0.5, 115.5), v(0., 0.5, 126.5), 3.12, 14);
    p(
        &mut gasket,
        v(0., 0.48, 119.7),
        v(0., 0.48, 121.5),
        5.52,
        20,
    );
    // Smoothly bevelled helmet; independent smoked panoramic sensor window.
    fairing(
        &mut shell,
        v(0., 0.45, 123.),
        v(0., -0.65, 156.),
        v(1., 0., 0.),
        &[
            (0., 4.4, 6.6),
            (0.10, 7.3, 8.9),
            (0.29, 10.4, 11.8),
            (0.57, 11.0, 12.2),
            (0.80, 9.6, 11.2),
            (0.95, 6.2, 8.0),
            (1., 4.0, 4.7),
        ],
        36,
    );
    fairing(
        &mut visor,
        v(0., -5.0, 131.8),
        v(0., -5.3, 148.4),
        v(1., 0., 0.),
        &[
            (0., 2.8, 5.1),
            (0.20, 6.3, 10.3),
            (0.62, 6.4, 10.5),
            (0.90, 6.0, 8.5),
            (1., 3.7, 5.2),
        ],
        32,
    );
    p(
        &mut leds,
        v(-4.3, -11.75, 141.9),
        v(4.3, -11.75, 141.9),
        0.32,
        12,
    );
    for x in [-11.4, 11.4] {
        let s = if x < 0. { -1. } else { 1. };
        p(
            &mut dark,
            v(x, 0.6, 140.),
            v(x + s * 1.1, 0.6, 140.),
            4.70,
            24,
        );
        p(
            &mut steel,
            v(x + s * 1.12, 0.6, 140.),
            v(x + s * 1.55, 0.6, 140.),
            3.41,
            20,
        );
        p(
            &mut visor,
            v(x + s * 1.55, 0.6, 140.),
            v(x + s * 1.83, 0.6, 140.),
            1.81,
            14,
        );
    }
    // Anthropomorphic legs: bearing covers front/back, slimmer shins,
    // individually contrasted sole sections and dual rod ankle linkage.
    for (x, y, kx, ky) in [(-11.0, 7.0, -17.2, 3.8), (11.3, -9.6, 17.9, -10.0)] {
        let hip = v(x, 1.0, 70.5);
        let knee = v(kx, ky, 42.6);
        let ankle = v(kx + 1.6, y, 14.8);
        hinge(&mut dark, &mut steel, hip, 5.41, 5.4);
        limb(&mut shell, hip, knee, 6.45, 6.72);
        hinge(&mut dark, &mut steel, knee, 5.5, 5.7);
        limb(&mut shell, knee, ankle, 5.72, 5.38);
        hinge(&mut dark, &mut steel, ankle, 3.55, 4.8);
        for dx in [-3.35, 3.35] {
            actuator(
                &mut steel,
                &mut dark,
                knee + v(dx, 3.2, -4.0),
                ankle + v(dx, 3.1, 0.8),
                0.92,
            );
        }
        b(&mut soles, [ankle.x, y - 3.5, 7.25], [12.35, 21.6, 2.50]);
        fairing(
            &mut shell,
            v(ankle.x, y - 13.8, 10.25),
            v(ankle.x, y + 6.6, 11.),
            v(0., 0., 1.),
            &[
                (0., 4.25, 1.57),
                (0.19, 6.0, 2.12),
                (0.50, 6.18, 3.55),
                (0.84, 5.58, 4.24),
                (1., 4.82, 3.48),
            ],
            22,
        );
        for i in 0..5 {
            b(
                &mut gasket,
                [ankle.x, y - 12.4 + i as f64 * 1.7, 8.52],
                [9.1, 0.54, 0.32],
            );
        }
    }
    // Left wrist and thumb are behind the neck; fingers go around the
    // treble edge before curling forward. The picking hand stays wholly
    // on the string-facing side, with only the pick approaching a string.
    let left_hand = g(58., -11.65, -13.6);
    let touch = g(-5.4, 0.65, -35.55);
    let right_hand = touch + v(-7.0, -8.4, 5.6);
    for (left, shoulder, elbow, palm) in [
        (true, v(20.1, -1.7, 110.3), v(36., -11., 93.), left_hand),
        (
            false,
            v(-20.1, -1.7, 110.3),
            v(-34.0, -47.0, 98.5),
            right_hand,
        ),
    ] {
        let sign = if left { 1. } else { -1. };
        let wrist = palm
            + if left {
                v(2.4, 1.9, 1.0)
            } else {
                v(-3.2, -1.6, 1.8)
            };
        hinge(&mut dark, &mut steel, shoulder, 5.65, 4.45);
        limb(&mut shell, shoulder, elbow, 5.32, 5.06);
        hinge(&mut dark, &mut steel, elbow, 4.13, 3.45);
        limb(&mut shell, elbow, wrist, 4.0, 3.7);
        hinge(&mut dark, &mut steel, wrist, 2.1, 2.1);
        for dx in [-2.4, 2.4] {
            actuator(
                &mut steel,
                &mut dark,
                elbow + v(dx, 2.75, 0.4),
                wrist + v(dx, 1.15, 0.23),
                0.64,
            );
        }
        let far = palm
            + if left {
                v(-3., 0.6, -1.1)
            } else {
                v(3., -0.8, -1.8)
            };
        fairing(
            &mut dark,
            wrist,
            far,
            v(0., 1., 0.),
            &[
                (0.10, 1.8, 1.8),
                (0.43, 2.3, 1.85),
                (0.79, 2.28, 1.55),
                (1., 1.62, 1.1),
            ],
            14,
        );
        if left {
            for j in 0..4 {
                let u = 55.6 + j as f64 * 2.7;
                let root = palm + v(-2.2 + j as f64 * 0.9, 0.85, 0.25);
                let a = g(u, -12.4, -19.2);
                let b = g(u, -10.9, -35.9);
                let tip = g(u, -5.7 + j as f64 * 1.05, -35.5);
                p(&mut steel, root, a, 0.54, 8);
                p(&mut dark, a, b, 0.55, 8);
                p(&mut gasket, b, tip, 0.51, 8);
            }
            p(
                &mut gasket,
                palm + v(0.9, 0.0, 0.7),
                g(59., -2.6, -14.5),
                0.77,
                9,
            );
        } else {
            for j in 0..4 {
                let k = j as f64;
                let a = palm + v(1.9, -1.4 + k * 0.45, 0.5 - k * 0.82);
                let b = a + v(2.5, -0.28, -1.5);
                let tip = b + v(1.55, 0.35, -1.1);
                p(&mut steel, a, b, 0.55, 8);
                p(&mut gasket, b, tip, 0.53, 8);
            }
            let thumb = palm + v(1.5, 0.7, 0.8);
            p(&mut gasket, thumb, thumb + v(4.0, 0.44, -2.35), 0.70, 8);
        }
        let points = [
            shoulder + v(0., 3.9, 1.1),
            shoulder + v(sign * 3.3, 4.7, -3.9),
            elbow + v(-sign * 2.7, 3.1, 5.6),
            elbow + v(sign * 1.8, 3.7, 1.2),
            elbow + v(sign * 2.5, 3.1, -3.3),
        ];
        for q in points.windows(2) {
            p(&mut wire, q[0], q[1], 0.74, 9);
        }
    }

    // Only the narrow polymer pick approaches the string plane.
    let a = right_hand + v(5.1, -0.23, -3.2);
    let b = right_hand + v(7.7, -0.1, -3.9);
    tri(&mut wire, [a, b, touch]);
    tri(
        &mut wire,
        [
            a + v(0., 0.13, 0.),
            touch + v(0., 0.13, 0.),
            b + v(0., 0.13, 0.),
        ],
    );

    Ok(vec![
        coat(
            solid(
                &format!("{id} · warm-gray humanoid formed shells"),
                shell,
                [208, 214, 214],
                0.,
                0.38,
                1.50,
            )?,
            0.43,
            0.25,
        )?,
        solid(
            &format!("{id} · black joint housings sternum and hands"),
            dark,
            [44, 47, 50],
            0.,
            0.48,
            1.52,
        )?,
        solid(
            &format!("{id} · satin steel hinges linear actuators and phalanges"),
            steel,
            [153, 164, 170],
            1.,
            0.34,
            1.50,
        )?,
        coat(
            solid(
                &format!("{id} · smoked panoramic optical visor"),
                visor,
                [24, 43, 50],
                0.,
                0.19,
                1.53,
            )?,
            0.76,
            0.13,
        )?,
        solid(
            &format!("{id} · recessed elastomer seals and fingertip pads"),
            gasket,
            [52, 50, 48],
            0.,
            0.66,
            1.49,
        )?,
        solid(
            &format!("{id} · pale cyan status and sensor strips"),
            leds,
            [117, 207, 208],
            0.,
            0.28,
            1.49,
        )?,
        solid(
            &format!("{id} · insulated copper-orange harness"),
            wire,
            [148, 77, 43],
            0.,
            0.51,
            1.48,
        )?,
        solid(
            &format!("{id} · synthetic carbon-rubber foot soles"),
            soles,
            [38, 39, 39],
            0.,
            0.72,
            1.52,
        )?,
    ])
}
