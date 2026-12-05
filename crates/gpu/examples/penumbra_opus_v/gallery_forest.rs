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

pub(super) fn scattered(placements: &[(f64, f64, f64, u32)]) -> R<Vec<ProductMesh>> {
    scatter::scattered(placements)
}

mod scatter {
    //! Low-budget, layer-stepped FDM model trees. Keep the 20 hero trees separate.
    use super::super::{R, append, pipe, solid, tri, tube};
    use solidcraft_geom::Mesh;
    use solidcraft_kernel_api::Vec3;
    use solidcraft_render::ProductMesh;

    const FINISHES: [(&str, [u8; 3], f64); 6] = [
        ("pine-green matte conifers", [57, 91, 63], 0.79),
        ("blue-spruce satin conifers", [66, 104, 100], 0.58),
        ("lichen-green filled conifers", [101, 114, 68], 0.86),
        ("fern matte broadleaf", [80, 107, 60], 0.74),
        ("amber satin broadleaf", [150, 104, 56], 0.57),
        ("auburn recyclable broadleaf", [128, 77, 62], 0.82),
    ];

    fn hash(mut n: u32) -> u32 {
        n ^= n >> 16;
        n = n.wrapping_mul(0x7feb_352d);
        n ^= n >> 15;
        n = n.wrapping_mul(0x846c_a68b);
        n ^ (n >> 16)
    }

    fn tree(dst: &mut Mesh, x: f64, y: f64, z: f64, seed: u32, kind: usize) {
        let pick = f64::from(seed & 255) / 255.;
        let height = 37. + 25. * pick;
        let radius = if kind < 3 {
            11.6 + f64::from((seed >> 8) & 31) / 31. * 3.2
        } else {
            14. + f64::from((seed >> 8) & 31) / 31. * 4.65
        };
        let rot = std::f64::consts::TAU * f64::from((seed >> 13) & 255) / 256.;
        let trunk_z = height * if kind < 3 { 0.34 } else { 0.43 };
        let root = Vec3::new(x, y, z + 0.10);
        pipe(
            dst,
            root,
            root + Vec3::new(0., 0., trunk_z + 1.10),
            if kind < 3 { 2.15 } else { 2.85 },
            6,
        );

        // Each level has a flat raised rim followed by an inset face rather
        // than a texture-only line. Different radius laws produce fir skirts
        // and rounded broadleaf crowns using the same closed profile topology.
        let mut profile = Vec::with_capacity(14);
        let base = trunk_z + 0.38;
        for i in 0..6 {
            let q = f64::from(i) / 5.;
            let level = base + (height - base - 2.) * q;
            let width = if kind < 3 {
                radius * (1. - 0.84 * q)
            } else {
                radius * [0.54, 0.79, 1., 0.9, 0.67, 0.39][i as usize]
            };
            profile.extend([(width, level), (width * 0.92, level + 0.76 + 0.42 * pick)]);
        }
        // A small interior axis closure keeps all faces nondegenerate.
        profile.extend([(radius * 0.07, height), (radius * 0.07, base)]);
        let mut canopy = Mesh::default();
        tube(&mut canopy, &profile, 6);
        let (sin, cos) = rot.sin_cos();
        let mut spun = Mesh::default();
        for t in &canopy.triangles {
            tri(
                &mut spun,
                t.map(|i| {
                    let p = canopy.positions[i as usize];
                    Vec3::new(cos * p.x - sin * p.y, sin * p.x + cos * p.y, p.z)
                }),
            );
        }
        append(dst, &spun, root);
    }

    pub(super) fn scattered(placements: &[(f64, f64, f64, u32)]) -> R<Vec<ProductMesh>> {
        if placements.len() > 492 {
            return Err("scattered FDM trees may add at most 492 to the 20 hero trees".into());
        }
        let mut batches: [Mesh; 6] = std::array::from_fn(|_| Mesh::default());
        let mut ordinals = std::collections::BTreeSet::new();
        for &(x, y, z, ordinal) in placements {
            if ![x, y, z].iter().all(|v| v.is_finite()) || !ordinals.insert(ordinal) {
                return Err(
                    "scattered FDM tree placement needs finite coordinates and unique ordinal"
                        .into(),
                );
            }
            let seed = hash(ordinal);
            let kind = (seed % 6) as usize;
            tree(&mut batches[kind], x, y, z, seed, kind);
        }
        let mut out = Vec::new();
        for ((name, color, roughness), mesh) in FINISHES.into_iter().zip(batches) {
            if !mesh.triangles.is_empty() {
                out.push(solid(
                    format!("Scattered FDM · {name}"),
                    mesh,
                    color,
                    0.,
                    roughness,
                    1.5,
                )?);
            }
        }
        Ok(out)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn forest_is_repeatable_and_adds_492_trees_without_asset_or_mesh_excess() {
            let places: Vec<_> = (0..492).map(|i| (f64::from(i) * 50., 0., 0., i)).collect();
            let trees = scattered(&places).unwrap();
            let repeat = scattered(&places).unwrap();
            assert_eq!(trees.len(), 6);
            for (a, b) in trees.iter().zip(&repeat) {
                assert_eq!(a.mesh.triangles, b.mesh.triangles);
                assert_eq!(a.mesh.positions, b.mesh.positions);
            }
            let count: usize = trees.iter().map(|m| m.mesh.triangles.len()).sum();
            assert_eq!(count, 492 * (14 * 6 * 2 + 6 * 4));
            assert!(count <= 100_000);
            for m in trees {
                for q in &m.mesh.positions {
                    let x = q.x - (q.x / 50.).round() * 50.;
                    assert!(x.hypot(q.y) <= 20. && (0. ..=65.).contains(&q.z));
                }
            }
            assert!(scattered(&[(0., 0., 0., 5), (1., 1., 0., 5)]).is_err());
        }
    }
}
