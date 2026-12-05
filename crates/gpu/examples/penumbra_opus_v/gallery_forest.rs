//! Small FDM-printed forest specimens; layer grooves and seams are geometry.
use super::{R, quad, solid, tri};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;
use std::f64::consts::TAU;

const N: usize = 20;
type Section = (f64, f64); // Z, radius

// Turned filament stack with a printable seam set at a fixed azimuth. Every
// distinct ring has a physical relief width; a smooth material alone cannot
// erase the difference. A phase-shifted five-lobe outline makes the crowns
// read as trees rather than perfectly smooth turned decorations.
fn print_shell(
    dst: &mut Mesh,
    center: (f64, f64),
    profile: &[Section],
    phase: f64,
    lobes: f64,
    stretch: f64,
) {
    let point = |j: usize, k: usize| {
        let (z, r) = profile[j];
        let k = k % N;
        let a = TAU * k as f64 / N as f64;
        let seam = if k == 0 { r.min(9.) * 0.045 } else { 0. };
        let rr = r * (1. + lobes * (5. * a + phase + z * 0.025).cos()) + seam;
        Vec3::new(
            center.0 + rr * a.cos(),
            center.1 + rr * a.sin() * stretch,
            z,
        )
    };
    for j in 0..profile.len() - 1 {
        for k in 0..N {
            quad(
                dst,
                [
                    point(j, k),
                    point(j, k + 1),
                    point(j + 1, k + 1),
                    point(j + 1, k),
                ],
            );
        }
    }
    let top = profile.len() - 1;
    let base_center = Vec3::new(center.0, center.1, profile[0].0);
    let top_center = Vec3::new(center.0, center.1, profile[top].0);
    for k in 0..N {
        tri(dst, [point(0, k + 1), point(0, k), base_center]);
        tri(dst, [point(top, k), point(top, k + 1), top_center]);
    }
}

// Piecewise-linear envelope, with a single shallow set-back at each FDM pass.
// Model height is millimetres: slightly overscale the layer pitch so it is
// visible in a macro and reads as stripes under a low-angle light.
fn layers(knots: &[Section], count: usize, groove: f64) -> Vec<Section> {
    let first = knots[0].0;
    let final_z = knots[knots.len() - 1].0;
    let step = (final_z - first) / count as f64;
    let radial = |z: f64| {
        let segment = knots.windows(2).find(|p| z <= p[1].0).unwrap();
        let f = (z - segment[0].0) / (segment[1].0 - segment[0].0);
        segment[0].1 * (1. - f) + segment[1].1 * f
    };
    let mut out = vec![knots[0]];
    for i in 0..count {
        let z = first + step * (i as f64 + 0.67);
        let lip = z + step * 0.17;
        let r = radial(z);
        out.push((z, r - groove.min(r * 0.18)));
        out.push((lip, radial(lip)));
    }
    out.push(knots[knots.len() - 1]);
    out
}

pub(super) fn trees(id: &str) -> R<Vec<ProductMesh>> {
    let variation = id
        .bytes()
        .fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
    let twist = (variation % 23) as f64 * 0.13;
    let flip = if variation % 2 == 0 { 1. } else { -1. };
    let mut bark = Mesh::default();
    let mut fir = Mesh::default();
    let mut foliage = Mesh::default();
    // Two stair-tier firs carry pointed canopies; the linden and the wider
    // pear-shaped broadleaf use barrel crowns and a clear exposed trunk.
    let trees = [
        ((-57. * flip, 13.), 118., 20., true, 0.),
        ((-21. * flip, -22.), 83., 25., false, 1.),
        ((19. * flip, 22.), 108., 22., true, 2.),
        ((54. * flip, -11.), 93., 26., false, 3.),
    ];
    for (center, h, w, conifer, k) in trees {
        let stem_top = h * 0.51;
        let trunk = layers(
            &[(0., 5.6), (stem_top * 0.15, 4.7), (stem_top, 3.1)],
            3,
            0.38,
        );
        print_shell(&mut bark, center, &trunk, twist + k, 0.06, 0.90);
        let (crown, dst, lobe, stretch) = if conifer {
            (
                vec![
                    (h * 0.28, w * 0.68),
                    (h * 0.33, w),
                    (h * 0.49, w * 0.55),
                    (h * 0.51, w * 0.78),
                    (h * 0.65, w * 0.36),
                    (h * 0.68, w * 0.54),
                    (h * 0.80, w * 0.25),
                    (h * 0.83, w * 0.34),
                    (h, 1.35),
                ],
                &mut fir,
                0.06,
                0.93,
            )
        } else {
            (
                vec![
                    (h * 0.40, w * 0.22),
                    (h * 0.47, w * 0.68),
                    (h * 0.62, w),
                    (h * 0.73, w * 0.96),
                    (h * 0.88, w * 0.69),
                    (h * 0.97, w * 0.36),
                    (h, w * 0.12),
                ],
                &mut foliage,
                0.10,
                0.78,
            )
        };
        // Include all pronounced silhouette knots (fir skirt lips especially):
        // uniformly spaced grooves alone would round off the intended tiers.
        let mut rings = layers(&crown, 10, 0.73);
        rings.extend(crown[1..crown.len() - 1].iter().copied());
        rings.sort_by(|a, b| a.0.total_cmp(&b.0));
        rings.dedup_by(|a, b| (a.0 - b.0).abs() < 0.03);
        print_shell(dst, center, &rings, twist + k, lobe, stretch);
    }
    [
        ("FDM forest · cocoa trunks", bark, [106, 74, 56], 0.63),
        ("FDM forest · deep pine filament", fir, [36, 101, 82], 0.55),
        (
            "FDM forest · fern and sage filament",
            foliage,
            [93, 139, 92],
            0.62,
        ),
    ]
    .into_iter()
    .map(|(name, m, color, rough)| solid(format!("{id} · {name}"), m, color, 0., rough, 1.47))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn four_prints_stay_within_the_assigned_clearance() {
        for id in ["forest-east", "forest-west"] {
            let parts = trees(id).unwrap();
            assert_eq!(parts.len(), 3);
            let mut min = [f64::INFINITY; 3];
            let mut max = [f64::NEG_INFINITY; 3];
            let mut tris = 0;
            for part in &parts {
                assert!(part.transmission.is_none() && part.opacity == 1.);
                tris += part.mesh.triangles.len();
                for p in &part.mesh.positions {
                    for (i, n) in [p.x, p.y, p.z].into_iter().enumerate() {
                        min[i] = min[i].min(n);
                        max[i] = max[i].max(n);
                    }
                }
            }
            let d = std::array::from_fn::<_, 3, _>(|i| max[i] - min[i]);
            eprintln!("{id}: {d:?} mm, {tris} triangles");
            assert!((110. ..175.).contains(&d[0]) && (70. ..125.).contains(&d[1]));
            assert!(min[2] == 0. && max[2] == 118. && tris <= 6_000);
            let independently = trees(id).unwrap();
            for (p, q) in parts.iter().zip(independently) {
                assert_eq!(p.mesh.positions, q.mesh.positions);
                assert_eq!(p.mesh.triangles, q.mesh.triangles);
            }
        }
    }
}
