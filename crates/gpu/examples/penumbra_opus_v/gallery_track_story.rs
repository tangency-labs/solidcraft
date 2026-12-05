//! Compact rally mishap: a concerned service robot, a genuinely empty crate
//! and two separate luminaire meshes. All dimensions are local millimetres.
use super::{R, append, block, pipe, quad, solid, tri};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;

type P = [f64; 3];

fn v([x, y, z]: P) -> Vec3 {
    Vec3::new(x, y, z)
}

fn b(dst: &mut Mesh, center: P, size: P) {
    append(dst, &block(center, size), v([0.; 3]));
}

fn p(dst: &mut Mesh, a: P, c: P, radius: f64, sides: usize) {
    pipe(dst, v(a), v(c), radius, sides);
}

fn chamfered(dst: &mut Mesh, center: P, half: P, bevel: f64) {
    let [x, y, z] = center;
    let [w, depth, h] = half;
    // Small bevels on the visible edges rather than a single toy cube.
    let section = [
        (-w + bevel, -h),
        (w - bevel, -h),
        (w, -h + bevel),
        (w, h - bevel),
        (w - bevel, h),
        (-w + bevel, h),
        (-w, h - bevel),
        (-w, -h + bevel),
    ];
    let point = |i: usize, side: f64| {
        let (u, w) = section[i % section.len()];
        v([x + u, y + depth * side, z + w])
    };
    for i in 0..section.len() {
        let a = point(i, -1.);
        let b = point(i + 1, -1.);
        let c = point(i + 1, 1.);
        let d = point(i, 1.);
        quad(dst, [a, d, c, b]);
        tri(dst, [v([x, y - depth, z]), a, b]);
        tri(dst, [v([x, y + depth, z]), c, d]);
    }
}

fn robot() -> [Mesh; 5] {
    let [mut armor, mut joints, mut steel, mut visor, mut pixels]: [Mesh; 5] =
        std::array::from_fn(|_| Mesh::default());
    // Feet squarely planted; asymmetric knees and arms show reaction to the
    // spill. Ends overlap their hinge geometry for an assembled silhouette.
    for (x, y, dx) in [(-23., -4., -1.), (-9., 3., 1.)] {
        chamfered(&mut joints, [x, y - 2., 2.4], [4.1, 7.2, 2.4], 0.7);
        let heel = [x, y, 4.0];
        let knee = [x + dx, y - 2.5, 11.5];
        let hip = [x - dx, 1., 21.5];
        p(&mut steel, heel, knee, 1.65, 8);
        p(&mut armor, knee, hip, 2.3, 10);
        p(
            &mut joints,
            [knee[0] - 3.2, knee[1], knee[2]],
            [knee[0] + 3.2, knee[1], knee[2]],
            2.7,
            12,
        );
        for y_off in [-5., -2., 1., 4.] {
            b(&mut steel, [x, y - 5. + y_off, 1.4], [6.8, 0.45, 1.]);
        }
    }
    chamfered(&mut armor, [-16., 0.8, 22.], [8.9, 4.3, 3.0], 1.1);
    p(&mut steel, [-16., 0.7, 23.], [-16., 0.7, 27.1], 3.8, 12);
    chamfered(&mut armor, [-16., 0., 33.], [9., 5.9, 7.5], 2.0);
    chamfered(&mut visor, [-16., -6.0, 33.], [7.6, 0.55, 5.2], 1.);
    for n in 0..4 {
        b(
            &mut steel,
            [-20.3 + n as f64 * 2.6, -6.80, 31.7],
            [1.1, 0.35, 3.2],
        );
    }
    b(&mut pixels, [-16., -6.73, 35.4], [8.8, 0.40, 0.65]);

    // Head is displaced toward the crate; eyebrows and little open mouth
    // read as a surprised face instead of a generic two-dot LED panel.
    p(&mut steel, [-16., 0., 39.], [-13., -1.5, 44.8], 2.0, 10);
    chamfered(&mut armor, [-12., -1.7, 49.], [7.5, 4.9, 5.7], 1.55);
    chamfered(&mut visor, [-12., -6.6, 49.], [6.4, 0.6, 4.35], 1.1);
    for (x, slope) in [(-15., -1.), (-9., 1.)] {
        b(&mut pixels, [x, -7.28, 49.7], [1.55, 0.5, 2.15]);
        p(
            &mut pixels,
            [x - 1.1, -7.35, 52.15 - slope * 0.38],
            [x + 1.1, -7.35, 52.15 + slope * 0.38],
            0.26,
            6,
        );
    }
    b(&mut pixels, [-11.9, -7.28, 46.7], [1.6, 0.48, 1.4]);

    for (shoulder, elbow, wrist) in [
        ([-24., 0., 37.], [-31., -4., 41.], [-31.5, -12., 50.]),
        ([-8., 0., 36.], [-2., -2., 31.], [3.7, -11., 27.]),
    ] {
        p(&mut armor, shoulder, elbow, 2.6, 10);
        p(&mut steel, elbow, wrist, 1.4, 10);
        p(
            &mut joints,
            [elbow[0] - 2.55, elbow[1], elbow[2]],
            [elbow[0] + 2.55, elbow[1], elbow[2]],
            2.1,
            10,
        );
        let [x, y, z] = wrist;
        chamfered(&mut joints, [x, y - 1.0, z], [2.4, 1.8, 2.4], 0.55);
        for lane in [-1.4, 0., 1.4] {
            p(
                &mut steel,
                [x + lane, y - 2., z + 0.45],
                [x + lane * 1.3, y - 4.3, z + 1.55],
                0.44,
                6,
            );
        }
    }
    [armor, joints, steel, visor, pixels]
}

fn empty_crate() -> [Mesh; 3] {
    let [mut boards, mut rails, mut nails]: [Mesh; 3] = std::array::from_fn(|_| Mesh::default());
    // Hollow interior with real gaps between two courses and three flooring
    // boards. All boards are part of the overturned crate, not loose offcuts.
    for x in [-8., 0., 8.] {
        b(&mut boards, [x, 0., 1.], [7.7, 17.4, 2.]);
    }
    for z in [4.0, 10.] {
        for x in [-11.3, 11.3] {
            b(&mut boards, [x, 0., z], [1.8, 18.0, 4.8]);
        }
        for y in [-8.7, 8.7] {
            b(&mut rails, [0., y, z], [21., 1.9, 4.8]);
        }
    }
    for x in [-10.2, 10.2] {
        for y in [-7.8, 7.8] {
            b(&mut rails, [x, y, 6.6], [2.3, 2.1, 13.2]);
            for z in [3.9, 9.5] {
                p(
                    &mut nails,
                    [x, y + y.signum(), z],
                    [x, y + y.signum() * 1.32, z],
                    0.41,
                    8,
                );
            }
        }
        b(&mut rails, [x, 0., 12.7], [2.2, 19.8, 1.7]);
    }
    // Rotate the whole assembly before grounding it, without filling its
    // mouth. Aperture points mostly toward the camera on local -Y.
    let (a, c) = 1.11_f64.sin_cos();
    let (s, t) = (-0.20_f64).sin_cos();
    let rotate = |p: Vec3| {
        let y = c * p.y - a * p.z;
        v([t * p.x - s * y, s * p.x + t * y, a * p.y + c * p.z])
    };
    let mut batch = [boards, rails, nails];
    let floor = batch
        .iter()
        .flat_map(|m| &m.positions)
        .map(|&p| rotate(p).z)
        .fold(f64::INFINITY, f64::min);
    for m in &mut batch {
        for p in &mut m.positions {
            *p = rotate(*p) + v([22., -2.0, -floor]);
        }
    }
    batch
}

fn lamp(x: f64) -> [Mesh; 2] {
    let [mut support, mut lens]: [Mesh; 2] = std::array::from_fn(|_| Mesh::default());
    b(&mut support, [x, 29., 1.15], [8.8, 8.8, 2.3]);
    p(&mut support, [x, 29., 1.8], [x, 29., 67.], 0.95, 10);
    p(&mut support, [x, 29., 63.], [x, 22., 66.3], 0.75, 8);
    b(&mut support, [x, 22., 66.4], [7., 4.8, 2.45]);
    b(&mut lens, [x, 22., 65.], [5.65, 3.6, 0.75]);
    [support, lens]
}

pub(super) fn pit_incident(id: &str) -> R<Vec<ProductMesh>> {
    let [armor, joints, steel, visor, pixels] = robot();
    let [boards, rails, nails] = empty_crate();
    let [left_mast, left_lens] = lamp(-42.);
    let [right_mast, right_lens] = lamp(42.);
    [
        (
            "startled pit bot orange panels",
            armor,
            [233, 124, 54],
            0.,
            0.43,
        ),
        (
            "pit bot graphite joints and boots",
            joints,
            [43, 47, 53],
            0.,
            0.71,
        ),
        (
            "pit bot chassis and claws",
            steel,
            [121, 145, 151],
            1.,
            0.32,
        ),
        ("pit bot smoked face panel", visor, [26, 40, 46], 0., 0.25),
        (
            "pit bot surprised mint pixels",
            pixels,
            [133, 255, 211],
            0.,
            0.38,
        ),
        (
            "tipped empty crate oak flooring",
            boards,
            [162, 108, 57],
            0.,
            0.62,
        ),
        (
            "tipped empty crate rough rails",
            rails,
            [116, 72, 43],
            0.,
            0.74,
        ),
        (
            "crate blackened nail heads",
            nails,
            [64, 69, 73],
            1.,
            0.47,
        ),
        ("western lamp mast", left_mast, [66, 75, 84], 1., 0.52),
        ("western lamp lens", left_lens, [255, 223, 154], 0., 0.29),
        ("eastern lamp mast", right_mast, [66, 75, 84], 1., 0.52),
        ("eastern lamp lens", right_lens, [255, 223, 154], 0., 0.29),
    ]
    .into_iter()
    .map(|(name, mesh, color, metal, rough)| {
        solid(&format!("{id} · {name}"), mesh, color, metal, rough, 1.49)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pit_story_keeps_grounded_and_within_reserved_clearance() {
        let bodies = pit_incident("story test").unwrap();
        assert_eq!(bodies.len(), 12);
        let iter = || bodies.iter().flat_map(|p| &p.mesh.positions);
        assert!(iter().all(|p| p.x.abs() <= 50. && p.y.abs() <= 40. && p.z >= -1e-8 && p.z <= 75.));
        assert!(iter().any(|p| p.z.abs() < 1e-8));
        assert_eq!(
            bodies
                .iter()
                .filter(|p| p.name.ends_with("lamp lens"))
                .count(),
            2
        );
        assert!(
            bodies
                .iter()
                .all(|p| p.opacity == 1. && p.transmission.is_none())
        );
    }
}
