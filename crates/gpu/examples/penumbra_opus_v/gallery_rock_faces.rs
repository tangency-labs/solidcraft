//! Original, faceted stone relief geometry. No textures or external assets.
//! The visitor sees the carving from -Y; all dimensions are in millimetres.
use super::{R, quad, solid, tri};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;
use std::f64::consts::TAU;

fn v(p: (f64, f64), y: f64) -> Vec3 {
    Vec3::new(p.0, y, p.1)
}

// The outline is counterclockwise in X/Z and star-shaped about its pivot.
// Contracting it as the face rises exposes a proper, lit chisel bevel.
fn carve(
    m: &mut Mesh,
    outline: &[(f64, f64)],
    p: (f64, f64),
    rear: f64,
    rim: f64,
    crest: f64,
    shrink: f64,
) {
    let wall = |i| v(outline[i], rear);
    let lip = |i| v(outline[i], rim);
    let face = |i: usize| {
        let q = outline[i];
        v(
            (p.0 + (q.0 - p.0) * shrink, p.1 + (q.1 - p.1) * shrink),
            crest + ((i * 11) % 7) as f64 * 0.13,
        )
    };
    for i in 0..outline.len() {
        let j = (i + 1) % outline.len();
        quad(m, [wall(i), wall(j), lip(j), lip(i)]);
        quad(m, [lip(i), lip(j), face(j), face(i)]);
        tri(m, [face(i), face(j), v(p, crest - 0.8)]);
        tri(m, [wall(j), wall(i), v(p, rear)]);
    }
}

fn oval(m: &mut Mesh, x: f64, z: f64, rx: f64, rz: f64, tilt: f64, rear: f64, front: f64) {
    let a: Vec<_> = (0..20)
        .map(|i| {
            let q = TAU * i as f64 / 20.;
            let (u, w) = (rx * q.cos(), rz * q.sin());
            (
                x + u * tilt.cos() - w * tilt.sin(),
                z + u * tilt.sin() + w * tilt.cos(),
            )
        })
        .collect();
    carve(m, &a, (x, z), rear, (rear + front) * 0.5, front, 0.78);
}

fn cliff_level(m: &mut Mesh, bottom: f64, top: f64, inset: f64, salt: usize) {
    const XY: [(f64, f64); 16] = [
        (-320., -17.),
        (-304., -46.),
        (-265., -53.),
        (-212., -50.),
        (-153., -56.),
        (-96., -52.),
        (-43., -55.),
        (13., -52.),
        (78., -57.),
        (132., -51.),
        (198., -56.),
        (252., -52.),
        (309., -43.),
        (329., -18.),
        (306., 63.),
        (-297., 59.),
    ];
    let rings: Vec<Vec<Vec3>> = [0., 0.20, 0.74, 1.]
        .iter()
        .enumerate()
        .map(|(r, t)| {
            XY.iter()
                .enumerate()
                .map(|(i, &(x, y))| {
                    let taper = 1. - inset - 0.014 * (*t);
                    let mut j = ((i * 13 + r * 7 + salt * 11) % 15) as f64 - 7.;
                    if r == 0 || r == 3 {
                        j *= 0.35;
                    }
                    // Keep the bas-reliefs buried against a continuous vertical wall.
                    let jy = if y < -40. { j * 0.25 } else { j };
                    Vec3::new(
                        x * taper + j,
                        y + jy + 2. * inset,
                        bottom + (top - bottom) * t + j * 0.35,
                    )
                })
                .collect()
        })
        .collect();
    for r in 0..3 {
        for i in 0..XY.len() {
            let j = (i + 1) % XY.len();
            quad(
                m,
                [rings[r][i], rings[r][j], rings[r + 1][j], rings[r + 1][i]],
            );
        }
    }
    for i in 0..XY.len() {
        let j = (i + 1) % XY.len();
        tri(m, [rings[0][j], rings[0][i], Vec3::new(0., 8., bottom)]);
        tri(m, [rings[3][i], rings[3][j], Vec3::new(0., 8., top + 3.)]);
    }
}

fn tux(main: &mut Mesh, pale: &mut Mesh, dark: &mut Mesh) {
    oval(main, -247., 118., 44., 64., 0., -37., -68.);
    oval(main, -247., 155., 32., 36., 0., -54., -74.);
    oval(main, -282., 111., 12., 31., -0.29, -50., -67.);
    oval(main, -212., 111., 12., 31., 0.29, -50., -67.);
    oval(pale, -247., 109., 29., 39., 0., -60., -75.);
    oval(pale, -264., 66., 19., 9., 0.18, -54., -76.);
    oval(pale, -230., 66., 19., 9., -0.18, -54., -76.);
    for x in [-257., -237.] {
        oval(pale, x, 163., 9., 13., 0., -67., -81.);
        oval(dark, x + 1., 161., 3.3, 6., 0., -77., -85.);
    }
    let beak = [(-265., 148.), (-247., 140.), (-228., 148.), (-247., 155.)];
    carve(pale, &beak, (-247., 148.), -66., -77., -87., 0.76);
}

fn worm(main: &mut Mesh, pale: &mut Mesh, dark: &mut Mesh, x: f64, z: f64, flip: f64) {
    // Mound, kinked neck, bulbous head, then independent raised eyes and lip.
    oval(
        main,
        x - 11. * flip,
        z - 47.,
        44.,
        15.,
        0.04 * flip,
        -39.,
        -65.,
    );
    oval(
        main,
        x + 1. * flip,
        z - 29.,
        21.,
        46.,
        -0.53 * flip,
        -49.,
        -72.,
    );
    oval(
        main,
        x + 13. * flip,
        z + 7.,
        28.,
        35.,
        0.22 * flip,
        -47.,
        -76.,
    );
    oval(
        main,
        x + 1. * flip,
        z + 31.,
        5.,
        13.,
        0.22 * flip,
        -49.,
        -69.,
    );
    for (dx, dz) in [(-9., 4.), (9., 0.)] {
        let (ex, ez) = (x + (dx + 13.) * flip, z + 16. + dz);
        oval(pale, ex, ez, 10., 13., -0.15 * flip, -69., -84.);
        oval(dark, ex + 3. * flip, ez - 1., 3.5, 6.1, 0., -81., -89.);
    }
    oval(
        dark,
        x + 18. * flip,
        z - 2.,
        15.,
        4.7,
        0.24 * flip,
        -72.,
        -83.,
    );
    oval(
        pale,
        x + 17. * flip,
        z + 0.4,
        11.,
        1.9,
        0.24 * flip,
        -79.,
        -85.,
    );
    oval(
        main,
        x + 25. * flip,
        z - 11.,
        14.,
        7.,
        0.12 * flip,
        -67.,
        -81.,
    );
}

fn pac(man: &mut Mesh, dark: &mut Mesh) {
    let (x, z) = (121., 121.);
    let start = 0.56;
    let mut outline = Vec::new();
    for i in 0..=34 {
        let theta = start + (TAU - 2. * start) * i as f64 / 34.;
        outline.push((x + 44. * theta.cos(), z + 46. * theta.sin()));
    }
    outline.push((x + 1., z + 1.));
    carve(man, &outline, (x - 8., z), -40., -62., -79., 0.86);
    oval(dark, x + 4., z + 26., 4., 5.4, 0., -76., -83.);
}

fn invader(m: &mut Mesh) {
    // Each square has caps but only exterior walls. The two eyes are holes
    // down to the cliff face, not circles painted on a flat plate.
    let rows = [
        "..##...##..",
        "...##.##...",
        "..#######..",
        ".##.###.##.",
        "###########",
        "##.#####.##",
        "##.#...#.##",
        "...##.##...",
    ];
    let cell = |i: isize, j: isize| {
        j >= 0
            && j < rows.len() as isize
            && i >= 0
            && i < 11
            && rows[j as usize].as_bytes()[i as usize] == b'#'
    };
    for j in 0..rows.len() as isize {
        for i in 0..11isize {
            if !cell(i, j) {
                continue;
            }
            let x = 183. + i as f64 * 12.;
            let z = 167. - j as f64 * 12.;
            let corners = [(x, z - 12.), (x + 12., z - 12.), (x + 12., z), (x, z)];
            let f = corners.map(|(u, w)| {
                let stone = (((u as i64 * 13 + w as i64 * 9).rem_euclid(19)) as f64 - 9.) * 0.17;
                v((u, w), -73. + stone)
            });
            let b = corners.map(|p| v(p, -43.));
            quad(m, f);
            quad(m, [b[3], b[2], b[1], b[0]]);
            for (k, (dx, dz)) in [(0, 1), (1, 0), (0, -1), (-1, 0)].into_iter().enumerate() {
                if !cell(i + dx, j + dz) {
                    let l = (k + 1) % 4;
                    quad(m, [b[k], b[l], f[l], f[k]]);
                }
            }
        }
    }
}

pub(super) fn relief(id: &str) -> R<Vec<ProductMesh>> {
    let mut cool = Mesh::default();
    let mut warm = Mesh::default();
    cliff_level(&mut cool, 0., 43., 0., 8);
    cliff_level(&mut warm, 41., 79., 0.026, 3);
    cliff_level(&mut cool, 77., 162., 0.008, 5);
    cliff_level(&mut warm, 158., 199., 0.032, 7);
    cliff_level(&mut cool, 197., 218., 0.082, 1);
    let mut head = Mesh::default();
    let mut left = Mesh::default();
    let mut right = Mesh::default();
    let mut arcade = Mesh::default();
    let mut pixel = Mesh::default();
    let mut pale = Mesh::default();
    let mut dark = Mesh::default();
    tux(&mut head, &mut pale, &mut dark);
    worm(&mut left, &mut pale, &mut dark, -126., 122., 1.);
    worm(&mut right, &mut pale, &mut dark, -8., 126., -1.);
    pac(&mut arcade, &mut dark);
    invader(&mut pixel);
    [
        ("Rushmore · cleaved cool granite", cool, [105, 111, 118]),
        ("Rushmore · warm limestone strata", warm, [130, 119, 108]),
        ("Rushmore · Tux", head, [118, 121, 125]),
        ("Rushmore · cartoon worm 01", left, [153, 136, 119]),
        ("Rushmore · cartoon worm 02", right, [135, 125, 116]),
        ("Rushmore · Pac-Man", arcade, [155, 142, 123]),
        ("Rushmore · pixel invader", pixel, [134, 140, 146]),
        ("Rushmore · pale stone eyes and beak", pale, [181, 172, 156]),
        ("Rushmore · dark mineral insets", dark, [75, 76, 80]),
    ]
    .into_iter()
    .map(|(name, m, color)| solid(format!("{id} · {name}"), m, color, 0., 0.86, 1.53))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn relief_fits_envelope_and_keeps_five_distinct_opaque_carvings() {
        let meshes = relief("fixture").unwrap();
        assert_eq!(meshes.len(), 9);
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut triangles = 0;
        for m in &meshes {
            assert!(m.transmission.is_none() && m.opacity == 1.);
            assert!(!m.mesh.triangles.is_empty());
            triangles += m.mesh.triangles.len();
            for p in &m.mesh.positions {
                for (i, n) in [p.x, p.y, p.z].into_iter().enumerate() {
                    lo[i] = lo[i].min(n);
                    hi[i] = hi[i].max(n);
                }
            }
        }
        let dims = std::array::from_fn::<_, 3, _>(|i| hi[i] - lo[i]);
        eprintln!("rock relief: {:?} mm; {triangles} triangles", dims);
        assert!((600. ..680.).contains(&dims[0]));
        assert!((110. ..170.).contains(&dims[1]));
        assert!((180. ..230.).contains(&dims[2]));
        assert!(triangles < 30_000);
        // Pixel outline has real walls, with exactly two opposite half-edges
        // per retained segment, even around the recessed eyes.
        let m = &meshes[6].mesh;
        let mut edges = BTreeMap::<([u64; 3], [u64; 3]), (usize, i32)>::new();
        for tri in &m.triangles {
            for i in 0..3 {
                let key = |n: u32| {
                    let p = m.positions[n as usize];
                    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
                };
                let (a, b) = (key(tri[i]), key(tri[(i + 1) % 3]));
                let (k, d) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
                let e = edges.entry(k).or_default();
                e.0 += 1;
                e.1 += d;
            }
        }
        assert!(edges.values().all(|e| *e == (2, 0)));
    }
}
