//! Animated fictional gantry crane for material and motion testing.
use super::{R, append, block, coat, pipe, solid};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;
use std::f64::consts::TAU;

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}
fn b(m: &mut Mesh, c: [f64; 3], d: [f64; 3]) {
    append(m, &block(c, d), Vec3::ZERO);
}
fn p(m: &mut Mesh, a: [f64; 3], z: [f64; 3], r: f64, n: usize) {
    pipe(m, v(a), v(z), r, n);
}

fn keys(phase: f64) -> R<(f64, f64, f64)> {
    if !phase.is_finite() || !(0.0..=1.0).contains(&phase) {
        return Err("Opus V gantry crane phase must be finite and in [0, 1]".into());
    }
    let a = TAU * if phase == 1. { 0. } else { phase };
    // The hoist can be stationary when the trolley moves fastest. Both loops
    // are differentiable through the wrap, with a quiet transverse sway.
    Ok((
        65. * a.sin(),
        58. + 17. * (2. * a).cos(),
        4. * (a + 0.46).sin(),
    ))
}

pub(super) fn crane(id: &str, phase: f64) -> R<Vec<ProductMesh>> {
    let (x, load_z, y) = keys(phase)?;
    let part = |name: &str, mesh, color, metal, rough| {
        solid(format!("{id} · {name}"), mesh, color, metal, rough, 1.5)
    };
    let mut frame = Mesh::default();
    for sx in [-1., 1.] {
        for sy in [-1., 1.] {
            b(&mut frame, [101. * sx, 50. * sy, 3.8], [23., 23., 7.6]);
            b(&mut frame, [101. * sx, 50. * sy, 72.], [6.3, 6.7, 128.6]);
            p(
                &mut frame,
                [101. * sx, 46. * sy, 16.],
                [85. * sx, 46. * sy, 56.],
                1.7,
                10,
            );
            p(
                &mut frame,
                [100. * sx, 49. * sy, 114.],
                [80. * sx, 28. * sy, 141.],
                1.7,
                10,
            );
        }
        b(&mut frame, [101. * sx, 0., 139.], [10., 111., 7.4]);
    }
    for y in [-16., 16.] {
        // Two painted box girders and separate machined running strips.
        b(&mut frame, [0., y, 144.], [218., 6., 11.]);
        for x in [-89., -56., -23., 23., 56., 89.] {
            b(&mut frame, [x, y, 151.2], [1.75, 8., 3.2]);
        }
    }

    let mut metal = Mesh::default();
    for ly in [-16., 16.] {
        b(&mut metal, [0., ly, 150.35], [218., 4.7, 1.68]);
    }
    for lx in [-91., 91.] {
        for ly in [-16., 16.] {
            b(&mut metal, [lx, ly, 153.], [2.4, 6., 3.12]);
        }
    }
    let mut trolley = Mesh::default();
    b(&mut trolley, [x, 0., 155.5], [27., 43., 6.]);
    b(&mut trolley, [x, 0., 164.], [17., 20., 10.8]);
    for dx in [-9., 9.] {
        // Wheel axles run across the bridge, while the trolley travels on X.
        for ty in [-16., 16.] {
            p(
                &mut trolley,
                [x + dx, ty - 2.7, 153.],
                [x + dx, ty + 2.7, 153.],
                2.65,
                14,
            );
        }
    }
    p(&mut trolley, [x, -8., 145.], [x, 8., 145.], 4.6, 18);

    let mut cable = Mesh::default();
    for dx in [-2.7, 2.7] {
        p(
            &mut cable,
            [x + dx, 0., 140.8],
            [x + dx, y, load_z + 35.],
            0.57,
            10,
        );
    }
    p(
        &mut cable,
        [x - 4., y, load_z + 33.],
        [x + 4., y, load_z + 33.],
        2.25,
        12,
    );
    p(
        &mut cable,
        [x, y, load_z + 30.8],
        [x, y, load_z + 27.7],
        1.55,
        10,
    );

    let mut lashing = Mesh::default();
    for dx in [-14., 14.] {
        for dy in [-8., 8.] {
            p(
                &mut lashing,
                [x, y, load_z + 27.64],
                [x + dx, y + dy, load_z + 10.06],
                0.81,
                10,
            );
        }
    }
    for dx in [-14., 14.] {
        for dy in [-9.55, 9.55] {
            b(&mut lashing, [x + dx, y + dy, load_z], [2.25, 0.64, 19.5]);
        }
        b(
            &mut lashing,
            [x + dx, y, load_z + 9.84],
            [2.25, 19.02, 0.58],
        );
        b(
            &mut lashing,
            [x + dx, y, load_z - 9.84],
            [2.25, 19.02, 0.58],
        );
    }

    let mut payload = Mesh::default();
    b(&mut payload, [x, y, load_z], [37., 18., 18.7]);
    for dx in [-12., 0., 12.] {
        b(&mut payload, [x + dx, y, load_z - 11.], [5., 22., 1.85]);
    }
    let mut markings = Mesh::default();
    for dx in [-94., 94.] {
        for row in 0..5 {
            b(
                &mut markings,
                [dx + 3.1 * f64::from(row) - 6.2, -19.09, 145.5],
                [1.59, 0.14, 6.],
            );
        }
    }
    b(&mut markings, [x, y - 9.08, load_z], [14., 0.12, 5.]);
    Ok(vec![
        coat(
            part(
                "crane orange enamel gantry",
                frame,
                [209, 131, 41],
                0.,
                0.43,
            )?,
            0.29,
            0.2,
        )?,
        part(
            "crane machined rail and stops",
            metal,
            [160, 177, 177],
            1.,
            0.26,
        )?,
        part(
            "crane graphite trolley and grooved drum",
            trolley,
            [66, 76, 82],
            1.,
            0.4,
        )?,
        part(
            "crane steel hoist line and hook block",
            cable,
            [159, 168, 173],
            1.,
            0.3,
        )?,
        part("crane blue load straps", lashing, [60, 92, 141], 0., 0.8)?,
        part(
            "crane painted payload and feet",
            payload,
            [76, 110, 110],
            0.,
            0.39,
        )?,
        part(
            "crane black warning strips and placard",
            markings,
            [33, 39, 43],
            0.,
            0.67,
        )?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loop_is_closed_and_moving_mechanism_stays_inside_load_bay() {
        let start = crane("Test", 0.).unwrap();
        let finish = crane("Test", 1.).unwrap();
        assert_eq!(start.len(), 7);
        for (a, b) in start.iter().zip(&finish) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.mesh.triangles, b.mesh.triangles);
            assert_eq!(a.mesh.positions, b.mesh.positions);
        }
        let mut min_clearance = f64::INFINITY;
        for i in 0..=64 {
            let frame = crane("Test", f64::from(i) / 64.).unwrap();
            for body in &frame {
                assert!(
                    body.mesh.positions.iter().all(|p| p.x.abs() <= 115.
                        && p.y.abs() <= 67.5
                        && p.z >= 0.
                        && p.z <= 180.)
                );
            }
            for b in &frame[3..6] {
                assert!(
                    b.mesh
                        .positions
                        .iter()
                        .all(|p| p.x.abs() < 89. && p.y.abs() < 39.)
                );
                min_clearance = min_clearance.min(
                    b.mesh
                        .positions
                        .iter()
                        .map(|p| p.z)
                        .fold(f64::INFINITY, f64::min),
                );
            }
        }
        assert!(min_clearance > 28.);
        let (sx, sz, _) = keys(0.).unwrap();
        let (qx, qz, _) = keys(0.25).unwrap();
        assert!((sx - qx).abs() > 60. && (sz - qz).abs() > 30.);
        assert_eq!(keys(0.25).unwrap().1, keys(0.75).unwrap().1);
        assert!(crane("Test", f64::NAN).is_err());
    }
}
