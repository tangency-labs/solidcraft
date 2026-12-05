//! Closed, modular details for the miniature industrial materials station.
use super::{R, append, block, coat, pipe, solid, tri, tube};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;
use std::f64::consts::TAU;

fn axis_x(source: &Mesh, x: f64, y: f64, z: f64) -> Mesh {
    let mut dst = Mesh::default();
    for t in &source.triangles {
        tri(
            &mut dst,
            t.map(|i| {
                let p = source.positions[i as usize];
                Vec3::new(x + p.z, y + p.x, z + p.y)
            }),
        );
    }
    dst
}

fn radial(profile: &[(f64, f64)], sides: usize) -> Mesh {
    let mut m = Mesh::default();
    tube(&mut m, profile, sides);
    m
}

pub(super) fn detail(id: &str) -> R<Vec<ProductMesh>> {
    let mut members = Vec::new();
    let part = |name: &str, mesh, color, metal, rough, ior| {
        solid(&format!("{id} · {name}"), mesh, color, metal, rough, ior)
    };

    // Annular faces retain a real center bore. A dark gasket separates the
    // raised faces and an eight-bolt pattern silhouettes against their edges.
    for (index, (x, y, z)) in [(-70., -38., 57.), (52., -47., 47.), (-12., -56., 36.)]
        .into_iter()
        .enumerate()
    {
        let collar = radial(&[(4.05, 0.), (9.5, 0.), (9.5, 2.), (4.05, 2.)], 32);
        let mut flanges = axis_x(&collar, x - 2.4, y, z);
        append(&mut flanges, &axis_x(&collar, x + 0.4, y, z), Vec3::ZERO);
        members.push(part(
            &format!("F{} machined split flange", index + 1),
            flanges,
            [183, 190, 197],
            1.,
            0.23,
            1.5,
        )?);
        let gasket = radial(
            &[(4.02, -0.37), (8.35, -0.37), (8.35, 0.37), (4.02, 0.37)],
            32,
        );
        members.push(part(
            &format!("F{} black gasket", index + 1),
            axis_x(&gasket, x, y, z),
            [32, 37, 39],
            0.,
            0.83,
            1.48,
        )?);
        let mut bolts = Mesh::default();
        for i in 0..8 {
            let a = TAU * f64::from(i) / 8.;
            let cy = y + 7.6 * a.cos();
            let cz = z + 7.6 * a.sin();
            for (p, q) in [(x - 3.55, x - 2.41), (x + 2.41, x + 3.55)] {
                pipe(
                    &mut bolts,
                    Vec3::new(p, cy, cz),
                    Vec3::new(q, cy, cz),
                    1.16,
                    6,
                );
            }
        }
        members.push(part(
            &format!("F{} eight hex bolt head and nut pairs", index + 1),
            bolts,
            [132, 140, 148],
            1.,
            0.38,
            1.5,
        )?);
    }

    // Coloured vises and nickel stems make the metal/paint boundary easy to
    // evaluate. The handwheel rims are open with a real underside.
    for (index, (x, y, z, paint)) in [
        (-41., -38., 57., [158, 53, 49]),
        (39., -56., 36., [54, 118, 130]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut casting = Mesh::default();
        pipe(
            &mut casting,
            Vec3::new(x - 4.5, y, z),
            Vec3::new(x + 4.5, y, z),
            6.6,
            14,
        );
        pipe(
            &mut casting,
            Vec3::new(x, y, z + 6.65),
            Vec3::new(x, y, z + 10.),
            3.2,
            12,
        );
        members.push(coat(
            part(
                &format!("V{} painted valve casting", index + 1),
                casting,
                paint,
                0.,
                0.41,
                1.49,
            )?,
            0.33,
            0.19,
        )?);
        let mut stem = Mesh::default();
        pipe(
            &mut stem,
            Vec3::new(x, y, z + 10.04),
            Vec3::new(x, y, z + 17.76),
            1.45,
            12,
        );
        members.push(part(
            &format!("V{} brushed stem", index + 1),
            stem,
            [179, 183, 172],
            1.,
            0.27,
            1.5,
        )?);
        let origin = Vec3::new(x, y, z + 18.);
        let mut wheel = Mesh::default();
        append(
            &mut wheel,
            &radial(
                &[(6.85, -0.65), (8.2, -0.65), (8.2, 0.65), (6.85, 0.65)],
                28,
            ),
            origin,
        );
        pipe(
            &mut wheel,
            origin + Vec3::new(0., 0., -0.8),
            origin + Vec3::new(0., 0., 0.8),
            2.25,
            12,
        );
        for i in 0..5 {
            let a = TAU * f64::from(i) / 5.;
            let v = Vec3::new(a.cos(), a.sin(), 0.);
            pipe(&mut wheel, origin + v * 2.35, origin + v * 6.79, 0.53, 8);
        }
        members.push(coat(
            part(
                &format!("V{} five-spoke coated handwheel", index + 1),
                wheel,
                paint,
                0.,
                0.29,
                1.49,
            )?,
            0.42,
            0.16,
        )?);
    }

    // The top raster really has openings: interleaved heights allow cross
    // bars to read as welded grating without co-planar coincident surfaces.
    let mut grating = Mesh::default();
    for x in (-96..=96).step_by(4) {
        append(
            &mut grating,
            &block([f64::from(x), -69.5, 16.], [1.1, 10.5, 1.45]),
            Vec3::ZERO,
        );
    }
    for y in [-75., -71.5, -67.5, -63.85] {
        append(
            &mut grating,
            &block([0., y, 14.95], [196., 0.85, 0.62]),
            Vec3::ZERO,
        );
    }
    for x in [-96., -48., 0., 48., 96.] {
        append(
            &mut grating,
            &block([x, -69.5, 11.3], [2.4, 6., 6.5]),
            Vec3::ZERO,
        );
    }
    members.push(part(
        "open galvanized service grating",
        grating,
        [144, 157, 165],
        1.,
        0.48,
        1.5,
    )?);

    let mut welds = Mesh::default();
    for (x, y, r, z) in [
        (-79., 6., 32., 53.),
        (4., 14., 27., 71.),
        (82., 21., 25., 76.),
    ] {
        let crown = radial(
            &[
                (r - 0.62, 0.),
                (r + 0.18, 0.),
                (r + 0.75, 0.65),
                (r + 0.12, 1.30),
                (r - 0.62, 1.30),
            ],
            48,
        );
        append(&mut welds, &crown, Vec3::new(x, y, z));
    }
    members.push(part(
        "oxidised weld crowns",
        welds,
        [109, 112, 121],
        1.,
        0.57,
        1.5,
    )?);

    let x = -26.;
    let y = -34.;
    let z = 91.;
    let mut bezel = Mesh::default();
    let mut dial = Mesh::default();
    let mut marks = Mesh::default();
    for cx in [x, x + 20.] {
        pipe(
            &mut bezel,
            Vec3::new(cx, y + 2., z),
            Vec3::new(cx, y, z),
            7.2,
            28,
        );
        pipe(
            &mut dial,
            Vec3::new(cx, y - 0.03, z),
            Vec3::new(cx, y - 0.62, z),
            6.15,
            28,
        );
        for i in 0..11 {
            let a = TAU * (0.30 + 0.64 * f64::from(i) / 10.);
            let v = Vec3::new(a.cos(), 0., a.sin());
            let c = Vec3::new(cx, y - 0.81, z);
            pipe(&mut marks, c + v * 4.63, c + v * 5.47, 0.15, 5);
        }
        let c = Vec3::new(cx, y - 0.83, z);
        pipe(&mut marks, c, c + Vec3::new(3.1, 0., 2.8), 0.23, 7);
    }
    members.push(part(
        "satin nickel instrument bezels",
        bezel,
        [182, 186, 172],
        1.,
        0.26,
        1.5,
    )?);
    members.push(part(
        "uncoated porcelain gauge dials",
        dial,
        [220, 222, 204],
        0.,
        0.65,
        1.52,
    )?);
    members.push(part(
        "gauge ticks and needles",
        marks,
        [33, 39, 48],
        0.,
        0.72,
        1.48,
    )?);
    let tag = block([4., -31.2, 107.], [17., 1.4, 7.]);
    members.push(coat(
        part(
            "enamel asset nameplate",
            tag,
            [197, 132, 51],
            0.,
            0.42,
            1.52,
        )?,
        0.31,
        0.23,
    )?);
    Ok(members)
}
