//! Small procession of sculpted camels and gift-bearing crowned figures.
use super::{R, append, block, pipe, quad, solid, tri};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;
use std::f64::consts::TAU;

const SIDES: usize = 10;
type Ring = (f64, f64, f64, f64, f64);

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

// Sections run bottom-to-top. The nonzero end radii receive flat caps.
fn loft(m: &mut Mesh, x: f64, y: f64, sections: &[Ring]) {
    let point = |(u, w, z, a, b): Ring, i| {
        let t = TAU * (i % SIDES) as f64 / SIDES as f64;
        Vec3::new(x + u + a * t.cos(), y + w + b * t.sin(), z)
    };
    for p in sections.windows(2) {
        for i in 0..SIDES {
            quad(
                m,
                [
                    point(p[0], i),
                    point(p[0], i + 1),
                    point(p[1], i + 1),
                    point(p[1], i),
                ],
            );
        }
    }
    let lo = sections[0];
    let hi = sections[sections.len() - 1];
    let center = |p: Ring| Vec3::new(x + p.0, y + p.1, p.2);
    for i in 0..SIDES {
        tri(m, [center(lo), point(lo, i + 1), point(lo, i)]);
        tri(m, [center(hi), point(hi, i), point(hi, i + 1)]);
    }
}

fn lump(m: &mut Mesh, x: f64, y: f64, z: f64, a: f64, b: f64, c: f64) {
    loft(
        m,
        x,
        y,
        &[
            (0., 0., z - c, a * 0.24, b * 0.24),
            (0., 0., z - c * 0.64, a * 0.78, b * 0.78),
            (0., 0., z, a, b),
            (0., 0., z + c * 0.64, a * 0.78, b * 0.78),
            (0., 0., z + c, a * 0.24, b * 0.24),
        ],
    );
}
fn box_at(m: &mut Mesh, p: [f64; 3], d: [f64; 3]) {
    append(m, &block(p, d), Vec3::ZERO);
}
fn strut(m: &mut Mesh, x: f64, y: f64, a: [f64; 3], b: [f64; 3], r: f64) {
    pipe(
        m,
        v([x + a[0], y + a[1], a[2]]),
        v([x + b[0], y + b[1], b[2]]),
        r,
        8,
    );
}

fn camel(m: &mut Mesh, x: f64, y: f64, ix: usize) {
    lump(m, x, y, 53., 14., 31., 15.);
    if ix == 1 {
        lump(m, x, y - 9., 65., 10., 10., 12.);
        lump(m, x, y + 11., 65., 10., 10., 13.);
    } else {
        lump(m, x, y + 4., 65., 11., 16., 14.);
    }
    loft(
        m,
        x,
        y,
        &[
            (0., -23., 48., 8., 8.),
            (0., -31., 58., 7., 6.),
            (0., -39., 69., 5.8, 5.3),
            (0., -41., 83., 4.7, 4.4),
            (0., -39., 93., 3.8, 3.8),
        ],
    );
    lump(m, x, y - 43., 93., 5.3, 9., 5.0);
    lump(m, x, y - 49., 91.9, 4.6, 5.0, 3.6);
    for side in [-1., 1.] {
        strut(
            m,
            x,
            y,
            [side * 2.7, -39., 95.],
            [side * 4., -38., 101.],
            1.45,
        );
        for front in [true, false] {
            let origin = if front { -19. } else { 20. };
            let shift = if (ix == 0) ^ (side > 0.) ^ front {
                4.
            } else {
                -2.
            };
            let knee = origin + if front { 2. } else { -7. };
            loft(
                m,
                x,
                y,
                &[
                    (side * 10., origin + shift, 2.4, 2., 2.8),
                    (side * 9.5, knee, 19., 1.95, 2.0),
                    (side * 9.2, knee - 1., 30., 2.8, 2.7),
                    (side * 9.0, origin, 48., 3.8, 4.8),
                ],
            );
            box_at(
                m,
                [x + side * 10., y + origin + shift - 0.7, 2.0],
                [5.3, 6.6, 4.],
            );
        }
    }
    strut(m, x, y, [0., 28., 56.], [1.2, 34., 45.], 1.8);
    strut(m, x, y, [1.2, 34., 45.], [2.5, 35., 37.], 1.6);
}

pub(super) fn procession(id: &str) -> R<Vec<ProductMesh>> {
    let mut result = Vec::with_capacity(9);
    let mut crowns = Mesh::default();
    let mut gifts = Mesh::default();
    let mut skin = Mesh::default();
    for (i, (x, y, fur, robe, height)) in [
        (-67., -13., [173, 115, 69], [44, 102, 128], 0.),
        (0., 13., [195, 151, 94], [143, 52, 65], 3.),
        (67., -6., [143, 98, 68], [55, 107, 81], -2.),
    ]
    .into_iter()
    .enumerate()
    {
        let mut mount = Mesh::default();
        camel(&mut mount, x, y, i);
        result.push(solid(
            format!("{id} · camel {}", i + 1),
            mount,
            fur,
            0.,
            0.46,
            1.48,
        )?);

        let mut cloth = Mesh::default();
        // Drape flares across the saddle; the two knee folds remain visible.
        loft(
            &mut cloth,
            x,
            y,
            &[
                (0., 4., 72., 11., 12.),
                (0., 3., 79., 10., 10.),
                (0., 2., 89. + height, 6., 5.),
                (0., 1., 100. + height, 7., 5.4),
                (0., 1., 105. + height, 4.3, 3.8),
            ],
        );
        for side in [-1., 1.] {
            lump(&mut cloth, x + side * 10., y - 2., 76., 3.8, 8.0, 8.3);
            strut(
                &mut cloth,
                x,
                y,
                [side * 5., 0., 100. + height],
                [side * 8., -6., 94. + height],
                2.7,
            );
            strut(
                &mut cloth,
                x,
                y,
                [side * 8., -6., 94. + height],
                [side * 5., -12., 94. + height],
                2.0,
            );
            lump(
                &mut skin,
                x + side * 4.8,
                y - 11.,
                94. + height,
                1.6,
                1.5,
                1.45,
            );
        }
        let vshift = [0.0, 1.6, -1.6][i];
        lump(&mut skin, x, y + vshift, 110. + height, 4.3, 4.1, 5.6);
        lump(
            &mut skin,
            x,
            y - 3.8 + vshift,
            109.8 + height,
            1.25,
            1.7,
            1.2,
        );
        // Distinct crown profiles: crenellated circlet, rising diadem, star finial.
        loft(
            &mut crowns,
            x,
            y + vshift,
            &[
                (0., 0., 113. + height, 4.35, 4.10),
                (0., 0., 116. + height, 5.2, 4.85),
                (0., 0., 117. + height, 5.05, 4.65),
            ],
        );
        for k in 0..(if i == 0 {
            5
        } else if i == 1 {
            3
        } else {
            1
        }) {
            let angle = if i == 1 {
                -TAU * 0.25 + (k as f64 - 1.) * 0.68
            } else {
                TAU * k as f64 / 5.
            };
            let radius = if i == 2 { 0. } else { 4.00 };
            let top = match i {
                0 => 119.,
                1 => {
                    if k == 1 {
                        123.
                    } else {
                        120.
                    }
                }
                _ => 124.,
            };
            strut(
                &mut crowns,
                x,
                y + vshift,
                [radius * angle.cos(), radius * angle.sin(), 116.5 + height],
                [radius * angle.cos(), radius * angle.sin(), top + height],
                if i == 2 { 1.1 } else { 1.25 },
            );
        }
        if i == 2 {
            lump(&mut crowns, x, y + vshift, 124. + height, 2.2, 1.05, 1.75);
        }
        match i {
            0 => {
                box_at(&mut gifts, [x, y - 12., 94.], [11., 7., 6.]);
                box_at(&mut crowns, [x, y - 12., 97.3], [11.3, 7.3, 1.2]);
            }
            1 => {
                lump(&mut gifts, x, y - 12., 94. + height, 3.9, 3.9, 3.5);
                lump(&mut crowns, x, y - 12., 97.8 + height, 2.1, 2.1, 1.6);
            }
            _ => {
                loft(
                    &mut gifts,
                    x,
                    y - 12.,
                    &[
                        (0., 0., 90. + height, 2.6, 2.6),
                        (0., 0., 94. + height, 3.5, 3.2),
                        (0., 0., 97. + height, 1.7, 1.7),
                    ],
                );
                lump(&mut crowns, x, y - 12., 98. + height, 1.9, 1.9, 1.2);
            }
        }
        result.push(solid(
            format!("{id} · rider {} robe", i + 1),
            cloth,
            robe,
            0.,
            0.48,
            1.5,
        )?);
    }
    result.push(solid(
        format!("{id} · crowns and gilt gift lids"),
        crowns,
        [219, 173, 85],
        1.,
        0.27,
        1.52,
    )?);
    result.push(solid(
        format!("{id} · enamel gifts"),
        gifts,
        [69, 106, 108],
        0.,
        0.27,
        1.51,
    )?);
    result.push(solid(
        format!("{id} · sculpted faces and hands"),
        skin,
        [187, 130, 96],
        0.,
        0.52,
        1.45,
    )?);
    Ok(result)
}
