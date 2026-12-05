//! Fictional industrial exhibit surrounding the close-up materials station.
use super::{R, append, block, coat, pipe, solid, tube};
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
fn t(m: &mut Mesh, c: [f64; 3], profile: &[(f64, f64)], segments: usize) {
    let mut object = Mesh::default();
    tube(&mut object, profile, segments);
    append(m, &object, v(c));
}
fn vessel(m: &mut Mesh, x: f64, y: f64, r: f64, h: f64) {
    // Chamfered formed heads and a closed spun shell with inner surface.
    t(
        m,
        [x, y, 1.],
        &[
            (r * 0.38, 0.),
            (r * 0.78, 3.),
            (r, 9.),
            (r, h - 10.),
            (r * 0.76, h - 3.),
            (r * 0.34, h),
            (r * 0.34, h - 2.),
            (r * 0.73, h - 4.),
            (r - 1.6, h - 11.),
            (r - 1.6, 10.),
            (r * 0.75, 4.),
            (r * 0.38, 2.),
        ],
        36,
    );
    p(m, [x, y, 1.01], [x, y, 3.8], r * 0.381, 28);
    p(m, [x, y, h - 0.8], [x, y, h + 0.97], r * 0.342, 28);
}

pub(super) fn campus(id: &str) -> R<Vec<ProductMesh>> {
    let part = |name: &str, mesh, color, metal, rough| {
        solid(format!("{id} · {name}"), mesh, color, metal, rough, 1.5)
    };
    let mut foundation = Mesh::default();
    b(&mut foundation, [0., -2., -3.1], [500., 296., 6.]);
    for (x, y, w, d) in [
        (-171., 106., 128., 62.),
        (157., 104., 172., 65.),
        (190., -37., 105., 105.),
        (-169., -70., 112., 95.),
    ] {
        b(&mut foundation, [x, y, 0.44], [w, d, 0.85]);
    }

    let mut columns = Mesh::default();
    let mut rings = Mesh::default();
    let mut ladders = Mesh::default();
    for (x, y, r, h) in [
        (-213., 107., 17., 228.),
        (-168., 102., 14., 194.),
        (-132., 111., 12., 157.),
    ] {
        vessel(&mut columns, x, y, r, h);
        let levels = [h * 0.34, h * 0.61, h * 0.83];
        for z in levels {
            t(
                &mut rings,
                [x, y, z],
                &[(r + 0.2, 0.), (r + 9., 0.), (r + 9., 1.45), (r + 0.2, 1.45)],
                32,
            );
            t(
                &mut ladders,
                [x, y, z + 10.],
                &[
                    (r + 8.8, 0.),
                    (r + 9.65, 0.),
                    (r + 9.65, 0.8),
                    (r + 8.8, 0.8),
                ],
                32,
            );
            for j in 0..10 {
                let a = TAU * f64::from(j) / 10.;
                let (u, w) = (x + (r + 9.2) * a.cos(), y + (r + 9.2) * a.sin());
                p(&mut ladders, [u, w, z + 1.5], [u, w, z + 9.95], 0.48, 6);
            }
        }
        let y = y - r - 5.;
        for dx in [-3.6, 3.6] {
            p(&mut ladders, [x + dx, y, 6.], [x + dx, y, h * 0.84], 0.8, 8);
        }
        for z in (12..(h * 0.82) as i32).step_by(7) {
            let z = f64::from(z);
            p(&mut ladders, [x - 2.73, y, z], [x + 2.73, y, z], 0.61, 8);
        }
    }

    let mut enamel = Mesh::default();
    let mut nests = Mesh::default();
    let mut steel = Mesh::default();
    for (x, y, r, h) in [
        (103., 108., 22., 106.),
        (165., 108., 26., 120.),
        (225., 104., 16., 78.),
    ] {
        vessel(&mut enamel, x, y, r, h);
        for z in [19., 29., h - 19.] {
            t(
                &mut steel,
                [x, y, z],
                &[
                    (r - 0.5, 0.),
                    (r + 0.8, 0.),
                    (r + 0.8, 1.15),
                    (r - 0.5, 1.15),
                ],
                32,
            );
        }
        for a in [0., TAU / 3., 2. * TAU / 3.] {
            let (ax, ay) = (x + r * 0.69 * a.cos(), y + r * 0.69 * a.sin());
            p(&mut nests, [ax, ay, 1.], [ax, ay, 9.5], 2.65, 10);
        }
        p(&mut steel, [x, y, h + 1.02], [x, y, h + 15.], 3.05, 14);
        p(
            &mut steel,
            [x - 7., y, h + 15.03],
            [x + 7., y, h + 15.03],
            2.45,
            12,
        );
        p(
            &mut steel,
            [x, y - r - 9., h * 0.52],
            [x, y - r - 0.03, h * 0.52],
            2.9,
            12,
        );
    }

    let mut storage = Mesh::default();
    for (x, y, r, h) in [
        (-203., -66., 30., 66.),
        (-147., -100., 24., 51.),
        (-157., -33., 18., 82.),
    ] {
        vessel(&mut storage, x, y, r, h);
        for z in [13., h - 12.] {
            t(
                &mut steel,
                [x, y, z],
                &[
                    (r - 0.32, 0.),
                    (r + 0.75, 0.),
                    (r + 0.75, 1.55),
                    (r - 0.32, 1.55),
                ],
                32,
            );
        }
        for dx in [-3.1, 3.1] {
            p(
                &mut ladders,
                [x + dx, y - r - 2.8, 2.],
                [x + dx, y - r - 2.8, h - 1.],
                0.6,
                6,
            );
        }
        for z in (8..h as i32).step_by(7) {
            p(
                &mut ladders,
                [x - 2.45, y - r - 2.8, f64::from(z)],
                [x + 2.45, y - r - 2.8, f64::from(z)],
                0.52,
                6,
            );
        }
    }

    let mut cooling = Mesh::default();
    let mut fins = Mesh::default();
    let mut fans = Mesh::default();
    for (x, y, h, w) in [
        (182., -77., 62., 57.),
        (206., -20., 74., 58.),
        (154., 23., 52., 39.),
    ] {
        b(&mut cooling, [x, y, 6.8], [w, 38., 10.4]);
        for dx in [-w * 0.44, w * 0.44] {
            b(
                &mut cooling,
                [x + dx, y, (h + 12.1) * 0.5],
                [4.3, 36., h - 12.14],
            );
        }
        b(&mut cooling, [x, y, h], [w, 38., 4.]);
        for z in (15..(h - 3.) as i32).step_by(4) {
            b(&mut fins, [x, y, f64::from(z)], [w * 0.83, 33., 1.27]);
        }
        t(
            &mut steel,
            [x, y, h + 2.08],
            &[(12.6, 0.), (17.2, 0.), (17.2, 2.1), (12.6, 2.1)],
            32,
        );
        p(&mut fans, [x, y, h + 2.11], [x, y, h + 5.6], 2.45, 14);
        for j in 0..7 {
            let a = TAU * f64::from(j) / 7.;
            p(
                &mut fans,
                [x + 3.1 * a.cos(), y + 3.1 * a.sin(), h + 3.3],
                [
                    x + 12.04 * (a + 0.19).cos(),
                    y + 12.04 * (a + 0.19).sin(),
                    h + 3.9,
                ],
                0.93,
                8,
            );
        }
    }

    let mut racks = Mesh::default();
    let mut hot = Mesh::default();
    let mut cold = Mesh::default();
    for x in [-111., -77., -40., 4., 49., 88., 126.] {
        for y in [71., 88.] {
            b(&mut racks, [x, y, 37.4], [2.65, 2.85, 74.55]);
        }
        b(&mut racks, [x, 79.5, 76.1], [3.5, 21., 2.65]);
        p(
            &mut racks,
            [x - 9., 71., 66.],
            [x - 1.6, 71., 75.8],
            0.86,
            8,
        );
        p(
            &mut racks,
            [x + 9., 88., 66.],
            [x + 1.6, 88., 75.8],
            0.86,
            8,
        );
    }
    for (is_hot, y, z, r) in [
        (true, 75., 83., 2.55),
        (false, 82., 83., 2.25),
        (false, 86.8, 91., 1.65),
    ] {
        let m = if is_hot { &mut hot } else { &mut cold };
        p(m, [-122., y, z], [144., y, z], r, 14);
        p(m, [-122., y, z + 0.06], [-127., y, z + 8.], r * 0.86, 12);
        p(m, [144., y, z + 0.05], [151., y, z - 8.], r * 0.87, 12);
        for x in [-97., -28., 45., 116.] {
            p(&mut steel, [x, y, z], [x + 1.45, y, z], r + 0.46, 14);
        }
    }

    Ok(vec![
        part(
            "campus · textured concrete hardstand",
            foundation,
            [117, 123, 122],
            0.,
            0.92,
        )?,
        part(
            "campus · satin distillation towers",
            columns,
            [172, 190, 195],
            1.,
            0.28,
        )?,
        part(
            "campus · weathered platform decking",
            rings,
            [110, 128, 134],
            1.,
            0.54,
        )?,
        part(
            "campus · yellow safety ladders and rails",
            ladders,
            [190, 139, 47],
            0.,
            0.64,
        )?,
        coat(
            part(
                "campus · coated reactor capsules",
                enamel,
                [73, 113, 127],
                0.,
                0.36,
            )?,
            0.36,
            0.18,
        )?,
        part(
            "campus · graphite reactor shoes",
            nests,
            [54, 60, 66],
            1.,
            0.62,
        )?,
        part(
            "campus · nickel collars and nozzles",
            steel,
            [178, 180, 167],
            1.,
            0.32,
        )?,
        coat(
            part(
                "campus · chalk-white storage vessels",
                storage,
                [204, 215, 201],
                0.,
                0.65,
            )?,
            0.17,
            0.29,
        )?,
        part(
            "campus · enamel cooling frames",
            cooling,
            [76, 110, 99],
            0.,
            0.50,
        )?,
        part(
            "campus · dark cooling fins and fan rotors",
            fins,
            [91, 111, 125],
            1.,
            0.54,
        )?,
        part(
            "campus · cooling fan impellers",
            fans,
            [54, 63, 69],
            0.,
            0.58,
        )?,
        part(
            "campus · elevated rack steelwork",
            racks,
            [127, 144, 148],
            1.,
            0.49,
        )?,
        part("campus · copper headers", hot, [180, 105, 66], 1., 0.31)?,
        part(
            "campus · blue-painted utility headers",
            cold,
            [57, 95, 162],
            0.,
            0.48,
        )?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn campus_preserves_the_close_up_bay_and_stays_within_budget() {
        let parts = campus("Pipeworks").unwrap();
        assert_eq!(parts.len(), 14);
        let triangles: usize = parts.iter().map(|p| p.mesh.triangles.len()).sum();
        assert!(
            (10_000..=35_000).contains(&triangles),
            "{triangles} triangles"
        );
        for (i, p) in parts.iter().enumerate() {
            assert!(p.mesh.positions.iter().all(|q| q.x.abs() <= 250.
                && q.y >= -150.
                && q.y <= 146.
                && q.z >= -7.
                && q.z <= 255.));
            if i != 0 {
                // Compact module spans x ±123, extends from y -91 to 61.
                assert!(
                    p.mesh
                        .positions
                        .iter()
                        .all(|q| q.x.abs() > 123. || q.y > 61. || q.y < -91.),
                    "campus feature overlaps close-up bay: {}",
                    p.name
                );
            }
        }
        let max_z = parts[1]
            .mesh
            .positions
            .iter()
            .map(|p| p.z)
            .fold(0., f64::max);
        assert!(max_z > 220.);
    }
}
