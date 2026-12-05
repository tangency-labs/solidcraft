//! Original procedural geometry, visually based on the 1959 single-cut
//! Les Paul Standard. The flame and sunburst are modeled, not a scan.
use super::{Point2, R, block, coat, outline_triangles, pipe, quad, rounded_outline, solid, tri};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;

const BRIDGE: f64 = -22.;
const NUT: f64 = 90.;
const MODEL_SCALE: f64 = NUT - BRIDGE;

const ROBOT_HEIGHT_MODEL_MM: f64 = 150.;
const REFERENCE_ROBOT_HEIGHT_MM: f64 = 1320.;
const REFERENCE_SCALE_LENGTH_MM: f64 = 628.65;
const INSTRUMENT_SCALE: f64 =
    ROBOT_HEIGHT_MODEL_MM / REFERENCE_ROBOT_HEIGHT_MM * REFERENCE_SCALE_LENGTH_MM / MODEL_SCALE;

/// One instrument transform for the carved body, all hardware and both
/// humanoid grips. The bridge-to-nut distance is anchored to the reference
/// string scale at the humanoid's world scale, not fitted by eye.
pub(super) fn guitar_point(u: f64, v: f64, y: f64) -> Vec3 {
    let extra = if u < BRIDGE {
        (u - BRIDGE) * 0.27
    } else if u > NUT {
        (u - NUT) * 0.41
    } else {
        0.
    };
    let u = (u + extra - 15.) * INSTRUMENT_SCALE + 15.;
    let v = v * INSTRUMENT_SCALE * 1.08;
    Vec3::new(
        -10. + u * 0.88 - v * 0.475,
        -32. + (y + 29.) * 0.56,
        71. + u * 0.475 + v * 0.88,
    )
}
fn g(u: f64, v: f64, y: f64) -> Vec3 {
    guitar_point(u, v, y)
}

fn inset(p: Point2, scale: f64) -> Point2 {
    (-8. + (p.0 + 8.) * scale, p.1 * scale)
}
fn fret(n: u32) -> f64 {
    BRIDGE + MODEL_SCALE * 2_f64.powf(-(n as f64) / 12.)
}
fn distance_to_outline(p: Point2, edge: &[Point2]) -> f64 {
    edge.iter()
        .zip(edge.iter().cycle().skip(1))
        .map(|(&a, &b)| {
            let d = (b.0 - a.0, b.1 - a.1);
            let q = (p.0 - a.0, p.1 - a.1);
            let t = ((q.0 * d.0 + q.1 * d.1) / (d.0 * d.0 + d.1 * d.1)).clamp(0., 1.);
            (q.0 - t * d.0).hypot(q.1 - t * d.1)
        })
        .fold(f64::INFINITY, f64::min)
}
fn local_box(m: &mut Mesh, center: [f64; 3], dimensions: [f64; 3]) {
    let source = block(center, dimensions);
    for ids in source.triangles {
        let [a, b, c] = ids.map(|i| source.positions[i as usize]);
        // Swapping local Y/Z is orientation reversing.
        tri(m, [g(a.x, a.y, a.z), g(c.x, c.y, c.z), g(b.x, b.y, b.z)]);
    }
}
fn mapped_face(m: &mut Mesh, pts: &[Point2], depth: f64) -> R<()> {
    for [a, b, c] in outline_triangles(pts)? {
        tri(m, [pts[a], pts[b], pts[c]].map(|(x, y)| g(x, y, depth)));
    }
    Ok(())
}
fn top_y(p: Point2) -> f64 {
    let r = ((p.0 + 8.) / 44.).powi(2) + (p.1 / 30.).powi(2);
    -29.8 - 1.6 * (1. - r).max(0.).powi(2)
}
fn color_at(p: Point2, edge: &[Point2]) -> (usize, usize) {
    let d = distance_to_outline(p, edge);
    let b = (d / 12.3).clamp(0., 0.99999);
    let center_matched = p.1.abs();
    let wave = (p.0 * 0.79
        + 1.4 * (center_matched * 0.29).sin()
        + 0.40 * (p.0 * 0.2 + center_matched).sin())
    .cos();
    ((b * 6.) as usize, usize::from(wave > 0.14))
}

pub(super) fn guitar(id: &str) -> R<Vec<ProductMesh>> {
    let contour = rounded_outline(
        &[
            (-43., -12.),
            (-38., -20.),
            (-27., -26.),
            (-12., -27.),
            (1., -24.),
            (10., -18.),
            (10., -11.),
            (18., -8.5),
            (24., -7.),
            (24., 7.),
            (21., 14.),
            (14., 19.),
            (7., 20.),
            (0., 18.),
            (-12., 25.),
            (-30., 25.),
            (-40., 18.),
            (-45., 6.),
        ],
        5,
    );
    let forward: Vec<_> = contour.iter().map(|&p| inset(p, 0.96)).collect();
    let mut mahogany = Mesh::default();
    let mut trim = Mesh::default();
    for i in 0..contour.len() {
        let j = (i + 1) % contour.len();
        let lower = |i: usize, y| g(contour[i].0, contour[i].1, y);
        let upper = |i: usize| g(forward[i].0, forward[i].1, top_y(forward[i]));
        quad(
            &mut mahogany,
            [
                lower(i, -27.5),
                lower(i, -19.8),
                lower(j, -19.8),
                lower(j, -27.5),
            ],
        );
        quad(
            &mut trim,
            [upper(i), lower(i, -27.5), lower(j, -27.5), upper(j)],
        );
    }
    for [a, b, c] in outline_triangles(&contour)? {
        tri(
            &mut mahogany,
            [contour[a], contour[c], contour[b]].map(|(u, v)| g(u, v, -19.8)),
        );
    }
    let mut maple: [Mesh; 12] = std::array::from_fn(|_| Mesh::default());
    let n = 16usize;
    for [a, b, c] in outline_triangles(&forward)? {
        let [p, q, r] = [forward[a], forward[b], forward[c]];
        let xy = |i: usize, j: usize| {
            let a = i as f64 / n as f64;
            let b = j as f64 / n as f64;
            (
                p.0 + (q.0 - p.0) * a + (r.0 - p.0) * b,
                p.1 + (q.1 - p.1) * a + (r.1 - p.1) * b,
            )
        };
        let draw = |ts: [Point2; 3], banks: &mut [Mesh; 12]| {
            let w = (
                ts.iter().map(|p| p.0).sum::<f64>() / 3.,
                ts.iter().map(|p| p.1).sum::<f64>() / 3.,
            );
            let (ring, grain) = color_at(w, &forward);
            tri(
                &mut banks[ring * 2 + grain],
                ts.map(|p| g(p.0, p.1, top_y(p))),
            );
        };
        for i in 0..n {
            for j in 0..n - i {
                draw([xy(i, j), xy(i + 1, j), xy(i, j + 1)], &mut maple);
                if i + j + 1 < n {
                    draw([xy(i + 1, j), xy(i + 1, j + 1), xy(i, j + 1)], &mut maple);
                }
            }
        }
    }
    let mut rosewood = Mesh::default();
    let mut head = Mesh::default();
    let mut pearl = Mesh::default();
    let mut nickel = Mesh::default();
    let mut plastics = Mesh::default();
    let mut amber = Mesh::default();
    for (u, width) in [(16., 15.4), (42., 14.8), (67., 13.4), (90., 12.5)] {
        local_box(&mut mahogany, [u, 0., -23.4], [25., width, 6.6]);
    }
    mapped_face(
        &mut rosewood,
        &[(12., -7.9), (90., -6.15), (90., 6.15), (12., 7.9)],
        -30.5,
    )?;
    let crown = [
        (90., -6.15),
        (96., -9.),
        (109., -10.2),
        (112., -7.7),
        (110.9, -4.),
        (112.6, 0.),
        (110.9, 4.),
        (112., 7.7),
        (109., 10.2),
        (96., 9.),
        (90., 6.15),
    ];
    mapped_face(&mut head, &crown, -30.7)?;
    local_box(&mut plastics, [90.25, 0., -31.0], [1., 12.5, 1.3]);
    mapped_face(
        &mut plastics,
        &[(-6., 8.5), (19., 7.8), (20.5, 12.), (5., 15.4), (-4., 15.)],
        -31.9,
    )?;
    for (u, v) in [(-18., 13.7), (-8., 18.5), (-8., 9.2), (1., 14.3)] {
        pipe(&mut amber, g(u, v, -31.), g(u, v, -33.5), 2.6, 28);
        pipe(&mut nickel, g(u, v, -33.5), g(u, v, -33.58), 1.0, 12);
        for j in 0..11 {
            let angle = std::f64::consts::TAU * j as f64 / 11.;
            let (a, b) = (u + 2.55 * angle.cos(), v + 2.55 * angle.sin());
            pipe(&mut amber, g(a, b, -31.25), g(a, b, -33.41), 0.18, 7);
        }
    }
    pipe(
        &mut plastics,
        g(10., -15., -31.),
        g(10., -15., -32.5),
        1.6,
        14,
    );
    pipe(
        &mut nickel,
        g(10., -15., -32.4),
        g(11., -15., -35.),
        0.55,
        9,
    );
    for u in [-12., 5.6] {
        local_box(&mut plastics, [u, 0., -31.2], [11., 18.2, 1.2]);
        local_box(&mut nickel, [u, 0., -32.5], [8.8, 15.2, 2.1]);
        for v in [-5., -3., -1., 1., 3., 5.] {
            pipe(
                &mut nickel,
                g(u + 1.9, v, -33.1),
                g(u + 1.9, v, -33.9),
                0.44,
                10,
            );
        }
    }
    local_box(&mut nickel, [-22., 0., -32.4], [3.3, 18.3, 3.8]);
    local_box(&mut nickel, [-33., 0., -32.5], [4.4, 16.2, 2.4]);
    for v in [-7.3, 7.3] {
        pipe(&mut nickel, g(-22., v, -31.5), g(-22., v, -35.0), 0.77, 14);
        pipe(&mut nickel, g(-33., v, -31.0), g(-33., v, -34.0), 1.04, 14);
    }
    for n in 1..=22 {
        let u = fret(n);
        let width = (7.85 - (u - 12.) * 0.022).max(6.);
        pipe(
            &mut nickel,
            g(u, -width, -30.65),
            g(u, width, -30.65),
            0.31,
            7,
        );
        if matches!(n, 3 | 5 | 7 | 9 | 12 | 15 | 17 | 19 | 21) {
            let p = fret(n) + (fret(n - 1) - fret(n)) * 0.31;
            let b = fret(n) + (fret(n - 1) - fret(n)) * 0.78;
            mapped_face(
                &mut pearl,
                &[(p, -2.8), (b, -3.6), (b, 3.6), (p, 2.8)],
                -30.56,
            )?;
        }
    }
    for i in 0..6 {
        let v = -5.0 + 2. * i as f64;
        let y = if i < 3 { -1. } else { 1. };
        let u = 97.5 + 4.4 * (if i < 3 { i } else { 5 - i }) as f64;
        let r = 0.11 + 0.018 * i as f64;
        local_box(
            &mut nickel,
            [-21.8 + (i % 3) as f64 * 0.32, v, -34.4],
            [1.5, 1.45, 0.7],
        );
        pipe(&mut nickel, g(-33., v, -33.6), g(-22., v, -34.83), r, 6);
        pipe(
            &mut nickel,
            g(-22., v, -34.83),
            g(NUT, v * 0.83, -32.),
            r,
            6,
        );
        pipe(
            &mut nickel,
            g(NUT, v * 0.83, -32.),
            g(u, y * 6.7, -32.8),
            r,
            6,
        );
        pipe(
            &mut nickel,
            g(u, y * 6.7, -30.8),
            g(u, y * 6.7, -33.1),
            0.81,
            10,
        );
        pipe(
            &mut nickel,
            g(u, y * 8.0, -29.),
            g(u, y * 11.7, -29.),
            1.0,
            10,
        );
        local_box(&mut plastics, [u, y * 12., -29.0], [3.3, 2.8, 2.2]);
    }
    let mut parts = vec![
        coat(
            solid(
                &format!("{id} · bound mahogany back and neck"),
                mahogany,
                [110, 52, 36],
                0.,
                0.40,
                1.49,
            )?,
            0.62,
            0.23,
        )?,
        solid(
            &format!("{id} · cream celluloid binding and guard"),
            trim,
            [235, 210, 157],
            0.,
            0.31,
            1.48,
        )?,
        solid(
            &format!("{id} · rosewood fretboard"),
            rosewood,
            [69, 38, 25],
            0.,
            0.52,
            1.49,
        )?,
        coat(
            solid(
                &format!("{id} · black headstock lacquer"),
                head,
                [26, 27, 29],
                0.,
                0.30,
                1.49,
            )?,
            0.64,
            0.20,
        )?,
        solid(
            &format!("{id} · trapezoid inlays"),
            pearl,
            [227, 215, 181],
            0.,
            0.27,
            1.51,
        )?,
        solid(
            &format!("{id} · nickel humbuckers bridge tailpiece frets and six strings"),
            nickel,
            [181, 185, 188],
            1.,
            0.25,
            1.5,
        )?,
        solid(
            &format!("{id} · cream switch rings nut and tuners"),
            plastics,
            [214, 191, 143],
            0.,
            0.36,
            1.48,
        )?,
        coat(
            solid(
                &format!("{id} · four amber Top Hat knobs"),
                amber,
                [181, 105, 38],
                0.,
                0.32,
                1.50,
            )?,
            0.51,
            0.19,
        )?,
    ];
    let pal = [
        [[112, 23, 19], [139, 27, 20]],
        [[147, 32, 21], [172, 43, 23]],
        [[177, 48, 20], [203, 65, 21]],
        [[201, 71, 22], [224, 95, 25]],
        [[217, 104, 28], [237, 136, 35]],
        [[223, 142, 40], [243, 179, 56]],
    ];
    for (i, (m, c)) in maple.into_iter().zip(pal.into_iter().flatten()).enumerate() {
        if m.triangles.is_empty() {
            continue;
        }
        parts.push(coat(
            solid(
                &format!("{id} · figured maple cherry burst {:02}", i + 1),
                m,
                c,
                0.,
                0.37,
                1.49,
            )?,
            0.86,
            0.19,
        )?);
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equal_temperament_and_six_string_hardware() {
        assert_eq!(fret(0), NUT);
        use solidcraft_geom::Vec3Geom;
        let scaled = (g(NUT, 0., -32.) - g(BRIDGE, 0., -32.)).len();
        let wanted = ROBOT_HEIGHT_MODEL_MM / REFERENCE_ROBOT_HEIGHT_MM * REFERENCE_SCALE_LENGTH_MM;
        assert!((scaled - wanted).abs() < 0.03);
        let full = (g(112.6, 0., -32.) - g(-45., 0., -32.)).len();
        assert!((0.72..0.77).contains(&(full / ROBOT_HEIGHT_MODEL_MM)));

        assert_eq!(fret(12), BRIDGE + MODEL_SCALE / 2.);
        assert!(fret(22) > BRIDGE && fret(22) < fret(12));
        let parts = guitar("Les Paul reference").unwrap();
        assert!(
            parts
                .iter()
                .filter(|m| m.name.contains("figured maple"))
                .count()
                >= 10
        );
        assert!(
            parts
                .iter()
                .any(|m| m.name.contains("six strings") && m.mesh.triangles.len() > 1800)
        );
    }
}
