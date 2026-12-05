//! Original robot/guitar fine-detail meshes; no external assets.
use super::{R, append, block, coat, pipe, quad, solid};
use solidcraft_geom::{Mesh, Vec3Geom};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;
use std::f64::consts::TAU;

fn g(u: f64, v: f64, y: f64) -> Vec3 {
    Vec3::new(-10. + u * 0.88 - v * 0.475, y, 71. + u * 0.475 + v * 0.88)
}

// Bevel the outline in instrument coordinates, with a bevel well above the
// spatial tolerance used to form triangle adjacency.
fn case(dst: &mut Mesh, u: f64, v: f64, du: f64, dv: f64, front: f64, rear: f64) {
    let c = du.min(dv) * 0.15;
    let points = [
        (u - du + c, v - dv),
        (u + du - c, v - dv),
        (u + du, v - dv + c),
        (u + du, v + dv - c),
        (u + du - c, v + dv),
        (u - du + c, v + dv),
        (u - du, v + dv - c),
        (u - du, v - dv + c),
    ];
    for i in 0..8 {
        let (a, b) = points[i];
        let (c, d) = points[(i + 1) % 8];
        quad(
            dst,
            [g(a, b, front), g(a, b, rear), g(c, d, rear), g(c, d, front)],
        );
        super::tri(dst, [g(u, v, front), g(a, b, front), g(c, d, front)]);
        super::tri(dst, [g(u, v, rear), g(c, d, rear), g(a, b, rear)]);
    }
}
fn g_pin(dst: &mut Mesh, u: f64, v: f64, y0: f64, y1: f64, r: f64, sides: usize) {
    pipe(dst, g(u, v, y0), g(u, v, y1), r, sides);
}

fn knob(dst: &mut Mesh, u: f64, v: f64) {
    const N: usize = 32;
    let r = |i: usize| if i % 2 == 0 { 2.35 } else { 2.11 };
    for i in 0..N {
        let a = TAU * i as f64 / N as f64;
        let b = TAU * (i + 1) as f64 / N as f64;
        let at = |rad: f64, t: f64, y| g(u + rad * t.cos(), v + rad * t.sin(), y);
        quad(
            dst,
            [
                at(r(i), a, -33.5),
                at(r(i), a, -30.6),
                at(r(i + 1), b, -30.6),
                at(r(i + 1), b, -33.5),
            ],
        );
        super::tri(
            dst,
            [g(u, v, -33.5), at(r(i), a, -33.5), at(r(i + 1), b, -33.5)],
        );
        super::tri(
            dst,
            [g(u, v, -30.6), at(r(i + 1), b, -30.6), at(r(i), a, -30.6)],
        );
    }
}

fn local_box(dst: &mut Mesh, center: [f64; 3], dims: [f64; 3]) {
    append(dst, &block(center, dims), Vec3::new(0., 0., 0.));
}
fn screw(dst: &mut Mesh, slot: &mut Mesh, x: f64, y: f64, z: f64, r: f64) {
    pipe(dst, Vec3::new(x, y, z), Vec3::new(x, y - 0.58, z), r, 12);
    local_box(slot, [x, y - 0.65, z], [1.40 * r, 0.12, 0.30 * r]);
}

pub(super) fn detail(id: &str) -> R<Vec<ProductMesh>> {
    let mut bridge = Mesh::default();
    let mut pickup = Mesh::default();
    let mut hardware = Mesh::default();
    let mut knobs = Mesh::default();
    let mut marks = Mesh::default();
    let mut panels = Mesh::default();
    let mut harness = Mesh::default();
    let mut cables = Mesh::default();
    // Common bridge and six independently staggered machined saddles.
    case(&mut bridge, -20.4, 0., 4.7, 7.8, -30.95, -29.12);
    for (i, v) in [-5., -3., -1., 1., 3., 5.].into_iter().enumerate() {
        let u = -20.8 + 0.29 * i as f64;
        case(&mut hardware, u, v, 1.63, 0.69, -31.74, -30.91);
        g_pin(&mut bridge, u - 1.10, v, -31.74, -32.15, 0.34, 8);
        // Visible round ball ends, behind the bridge.
        g_pin(&mut hardware, -24.25, v, -30.94, -31.40, 0.41, 12);
    }
    for (u, y) in [(-5.4, -31.25), (6.1, -31.04)] {
        case(&mut pickup, u, 0., 2.05, 7.10, y, -29.14);
        for v in [-5., -3., -1., 1., 3., 5.] {
            g_pin(&mut hardware, u, v, y, y - 0.52, 0.49, 12);
        }
        for v in [-6.4, 6.4] {
            g_pin(&mut bridge, u, v, y, y - 0.26, 0.36, 8);
        }
    }
    for (u, v) in [(-16.1, 13.3), (-7.3, 14.4), (0.7, 13.8)] {
        g_pin(&mut bridge, u, v, -29.14, -30.81, 2.52, 16);
        knob(&mut knobs, u, v);
        case(&mut marks, u + 1.25, v, 0.42, 0.19, -33.59, -33.50);
    }
    // A six-string nut with individual witness slots and six peg ferrules.
    case(&mut pickup, 91.4, 0., 0.68, 7.9, -31.05, -29.81);
    for (i, v) in [-5., -3., -1., 1., 3., 5.].into_iter().enumerate() {
        let peg_u = 93.0 + 4.0 * (i / 2) as f64;
        let peg_v = if i % 2 == 0 { -8.6 } else { 8.6 };
        g_pin(&mut bridge, peg_u, peg_v, -29.78, -30.51, 1.42, 14);
        g_pin(&mut hardware, peg_u, peg_v, -30.51, -32.22, 0.79, 12);
        pipe(
            &mut hardware,
            g(89.9, v * 0.8, -31.19),
            g(peg_u, peg_v, -31.90),
            0.21,
            6,
        );
    }
    // Seamed enamel access plates and service ports on still-exposed chassis.
    local_box(&mut panels, [0., -13.25, 99.], [31., 0.72, 10.2]);
    for (x, z) in [(-13., 95.5), (-13., 102.4), (13., 95.5), (13., 102.4)] {
        screw(&mut hardware, &mut harness, x, -13.61, z, 1.10);
    }
    local_box(&mut panels, [-3., -24.10, 116.8], [24., 0.38, 4.7]);
    for x in [-12.4, 6.6] {
        screw(&mut bridge, &mut harness, x, -24.31, 116.8, 0.76);
    }
    for i in 0..6 {
        local_box(
            &mut harness,
            [-8.75 + i as f64 * 2.4, -24.35, 116.8],
            [1.12, 0.21, 2.3],
        );
    }
    for (x, y) in [(-22., 13.), (28., -4.)] {
        for off in [-8.1, 8.1] {
            local_box(&mut panels, [x + off, y - 12.5, 16.20], [4.3, 10.5, 0.55]);
            pipe(
                &mut hardware,
                Vec3::new(x + off, y - 14.9, 16.47),
                Vec3::new(x + off, y - 14.9, 17.15),
                0.83,
                10,
            );
        }
    }
    // Continuous three-turn helical cable strain relief and clamping ferrules.
    for sign in [-1., 1.] {
        let at = |t: f64| {
            let a = 3.0 * TAU * t;
            Vec3::new(
                sign * (20. + 18. * t),
                -8.3 + 2.25 * a.cos(),
                98.5 + 3.1 * t + 2.25 * a.sin(),
            )
        };
        let sections = 48;
        let sides = 8;
        let point = |i: usize, k: usize| {
            let t = i as f64 / sections as f64;
            let f = (at(t + 0.001) - at(t - 0.001))
                .normalized()
                .expect("authored helix advances along x");
            let u = f
                .cross(Vec3::new(1., 0., 0.))
                .normalized()
                .expect("helix has positive winding radius");
            let v = f.cross(u);
            let ang = TAU * k as f64 / sides as f64;
            at(t) + (u * ang.cos() + v * ang.sin()) * 0.66
        };
        for i in 0..sections {
            for k in 0..sides {
                let j = (k + 1) % sides;
                quad(
                    &mut cables,
                    [point(i, k), point(i, j), point(i + 1, j), point(i + 1, k)],
                );
                if i == 0 {
                    super::tri(&mut cables, [at(0.), point(0, j), point(0, k)]);
                }
                if i + 1 == sections {
                    super::tri(
                        &mut cables,
                        [at(1.), point(sections, k), point(sections, j)],
                    );
                }
            }
        }
        for t in [0., 1.] {
            let p = at(t);
            pipe(
                &mut bridge,
                p - Vec3::new(0.65, 0., 0.),
                p + Vec3::new(0.65, 0., 0.),
                1.43,
                12,
            );
        }
    }
    Ok(vec![
        solid(
            &format!("{id} · machined satin bridge bezels and ferrules"),
            bridge,
            [177, 196, 205],
            1.,
            0.32,
            1.5,
        )?,
        solid(
            &format!("{id} · pickup bobbins and slotted nut"),
            pickup,
            [32, 28, 30],
            0.,
            0.33,
            1.47,
        )?,
        solid(
            &format!("{id} · polished saddles screws and pickup poles"),
            hardware,
            [210, 223, 230],
            1.,
            0.19,
            1.5,
        )?,
        solid(
            &format!("{id} · knurled black control caps"),
            knobs,
            [30, 33, 40],
            0.,
            0.42,
            1.49,
        )?,
        solid(
            &format!("{id} · control cap ivory index inlay"),
            marks,
            [241, 229, 185],
            0.,
            0.38,
            1.48,
        )?,
        coat(
            solid(
                &format!("{id} · lacquered access covers"),
                panels,
                [67, 130, 144],
                0.,
                0.31,
                1.49,
            )?,
            0.56,
            0.19,
        )?,
        solid(
            &format!("{id} · chassis vents and screwdriver slots"),
            harness,
            [27, 34, 41],
            0.,
            0.49,
            1.5,
        )?,
        solid(
            &format!("{id} · curled insulated shoulder wiring"),
            cables,
            [95, 53, 33],
            0.,
            0.48,
            1.5,
        )?,
    ])
}
