//! Decorative utility district: non-operational pipework for visual benchmarks.
use super::{R, append, block, coat, pipe, solid};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;

type V = [f64; 3];
fn b(m: &mut Mesh, center: V, size: V) {
    append(m, &block(center, size), Vec3::ZERO);
}
fn p(m: &mut Mesh, a: V, z: V, radius: f64, sides: usize) {
    pipe(
        m,
        Vec3::new(a[0], a[1], a[2]),
        Vec3::new(z[0], z[1], z[2]),
        radius,
        sides,
    );
}

const REAR_BANKS: usize = 3;
const REAR_TIERS: usize = 4;
const REAR_LINES: usize = 5;
const SIDE_SEGMENTS: usize = 3;
const SIDE_TIERS: usize = 4;
const SIDE_LINES: usize = 2;

pub(super) fn network(id: &str) -> R<Vec<ProductMesh>> {
    let part = |name: &str, m, color, metal, rough| {
        solid(format!("{id} · {name}"), m, color, metal, rough, 1.5)
    };
    let mut pads = Mesh::default();
    let mut rack = Mesh::default();
    let mut braces = Mesh::default();
    let mut elbows = Mesh::default();
    let mut metal = Mesh::default();
    let mut copper = Mesh::default();
    let mut blue = Mesh::default();
    let mut pale = Mesh::default();
    let mut jacket = Mesh::default();
    let mut valves = Mesh::default();
    let mut indicator = Mesh::default();

    // Three rear racks transition from lower exposed copper to overhead
    // painted utilities and insulated silver lines. Every row has five
    // physical center lines; the four tiers are obvious in silhouette.
    for bank in 0..REAR_BANKS {
        let cy = [173., 222., 270.][bank];
        for x in [-232., -161., -83., 0., 83., 161., 232.] {
            for dy in [-14., 14.] {
                b(&mut pads, [x, cy + dy, 3.], [8., 7., 6.]);
                b(
                    &mut rack,
                    [x, cy + dy, 61.5 + 7. * bank as f64],
                    [2.4, 3.3, 110.8 + 14. * bank as f64],
                );
            }
            for tier in 0..REAR_TIERS {
                let z = 32. + 24. * tier as f64 + 14. * bank as f64;
                b(&mut braces, [x, cy, z - 4.65], [2.7, 33., 2.4]);
                p(
                    &mut braces,
                    [x - 10., cy + 14., z - 12.],
                    [x - 1.42, cy + 14., z - 4.9],
                    0.7,
                    6,
                );
            }
        }
        for tier in 0..REAR_TIERS {
            for line in 0..REAR_LINES {
                let y = cy + (line as f64 - 2.) * 5.65;
                let z = 32. + 24. * tier as f64 + 14. * bank as f64;
                let material = (line + tier + 2 * bank) % 4;
                let dst = match material {
                    0 => &mut copper,
                    1 => &mut blue,
                    2 => &mut pale,
                    _ => &mut metal,
                };
                // Stagger terminal faces; non-overlapping center lines.
                let start = -237. + 3.1 * line as f64 - 2.6 * bank as f64;
                let end = 238. - 2.7 * line as f64 - 0.9 * tier as f64;
                let radius = [1.32, 1.72, 1.48, 1.17][material];
                p(dst, [start, y, z], [end, y, z], radius, 10);
                let ex = if (tier + line + bank) % 2 == 0 {
                    end
                } else {
                    start
                };
                let sign = if ex == end { 1. } else { -1. };
                // Three faceted centered tangent transitions read as formed
                // elbows. Keep the elbow a separate trim piece at the seam.
                let c0 = [ex + sign * 0.08, y, z];
                let c1 = [ex + sign * 3.1, y, z - 0.8];
                let c2 = [ex + sign * 5.7, y, z - 2.85];
                let c3 = [ex + sign * 6.9, y, z - 6.1];
                for (a, e) in [(c0, c1), (c1, c2), (c2, c3)] {
                    p(&mut elbows, a, e, radius * 0.94, 8);
                }
                if line % 2 == 0 {
                    let drop = 8. + 3. * ((bank + tier + line) % 3) as f64;
                    p(
                        dst,
                        [c3[0], y, c3[2] - 0.08],
                        [c3[0], y, c3[2] - drop],
                        radius * 0.82,
                        8,
                    );
                }
                // Visible removable sleeves and their repeatable collars.
                let cx = -138. + 24. * line as f64 + 5. * tier as f64;
                if (tier + line + bank) % 3 == 0 {
                    p(
                        &mut jacket,
                        [cx - 8., y, z],
                        [cx + 6., y, z],
                        radius + 0.38,
                        10,
                    );
                }
                for x in [cx - 9.2, cx + 6.6] {
                    p(&mut braces, [x, y, z], [x + 1.1, y, z], radius + 0.52, 10);
                }
                if (line + tier + bank) % 5 == 0 {
                    let x = 65. + 8. * line as f64;
                    p(
                        &mut valves,
                        [x - 2.7, y, z],
                        [x + 2.7, y, z],
                        radius + 0.93,
                        10,
                    );
                    p(&mut valves, [x, y, z + 1.95], [x, y, z + 5.25], 0.60, 8);
                    p(
                        &mut indicator,
                        [x - 1.75, y, z + 5.3],
                        [x + 1.75, y, z + 5.3],
                        0.65,
                        8,
                    );
                }
            }
        }
    }

    // Different rack language on each side, split into three discrete bays.
    // Leaving the ends open avoids crossing the hero's central close-up area.
    for sign in [-1., 1.] {
        let anchor = 286. + if sign > 0. { 18. } else { 0. };
        for section in 0..SIDE_SEGMENTS {
            let from = [-154., -48., 56.][section];
            let to = [-62., 42., 149.][section];
            for y in [from + 5., (from + to) / 2., to - 6.] {
                for dx in [-11., 11.] {
                    let x = sign * (anchor + dx);
                    b(&mut pads, [x, y, 3.8], [8., 8., 7.6]);
                    b(&mut rack, [x, y, 68.], [2.65, 2.9, 120.4]);
                }
                for tier in 0..SIDE_TIERS {
                    let z = 39. + tier as f64 * 24.;
                    b(&mut braces, [sign * anchor, y, z - 4.3], [25.4, 2.6, 2.0]);
                }
            }
            for tier in 0..SIDE_TIERS {
                for line in 0..SIDE_LINES {
                    let x = sign * (anchor + 10.3 * line as f64 - 5.3);
                    let z = 39. + tier as f64 * 24. + 3. * section as f64;
                    let kind = (line + section + tier + if sign > 0. { 1 } else { 0 }) % 4;
                    let dst = match kind {
                        0 => &mut copper,
                        1 => &mut blue,
                        2 => &mut pale,
                        _ => &mut metal,
                    };
                    let r = [1.29, 1.52, 1.73, 1.41][kind];
                    p(dst, [x, from, z], [x, to, z], r, 10);
                    let ey = if (line + section) % 2 == 0 { to } else { from };
                    let dir = if ey == to { 1. } else { -1. };
                    let ex = x + sign * 5.4;
                    p(
                        &mut elbows,
                        [x, ey + dir * 0.08, z],
                        [x + sign * 1.6, ey + dir * 3.1, z],
                        r,
                        8,
                    );
                    p(
                        &mut elbows,
                        [x + sign * 1.6, ey + dir * 3.1, z],
                        [ex, ey + dir * 4.4, z],
                        r,
                        8,
                    );
                    if (line + tier) % 2 == 0 {
                        let ny = (from + to) * 0.5 + 3.1;
                        // An outward branch and a downcomer, on alternating
                        // tiers only; west/east reaches differ.
                        let tx = sign * (anchor + 22. + 2.7 * section as f64);
                        p(dst, [x + sign * 0.24, ny, z], [tx, ny, z], r * 0.81, 8);
                        p(
                            &mut elbows,
                            [tx, ny, z - 0.02],
                            [tx + sign * 2.8, ny, z - 2.9],
                            r * 0.84,
                            8,
                        );
                        p(
                            dst,
                            [tx + sign * 2.8, ny, z - 3.0],
                            [tx + sign * 2.8, ny, z - 14.],
                            r * 0.79,
                            8,
                        );
                        p(
                            &mut valves,
                            [tx + sign * 2.8, ny, z - 11.],
                            [tx + sign * 2.8, ny, z - 8.],
                            r + 0.71,
                            10,
                        );
                        b(
                            &mut indicator,
                            [tx + sign * 2.8, ny + 2.6, z - 9.1],
                            [2.1, 1.5, 0.65],
                        );
                    } else {
                        p(
                            &mut jacket,
                            [x, from + 13., z],
                            [x, from + 29., z],
                            r + 0.46,
                            10,
                        );
                    }
                }
            }
        }
        for section in 0..3 {
            let x = sign * (354. + 2.0 * f64::from(section));
            let y = [-90., 17., 115.][section as usize];
            b(&mut pads, [x, y, 3.3], [10., 12., 6.6]);
            p(
                &mut pale,
                [x, y, 6.65],
                [x, y, 137. + 9. * f64::from(section)],
                2.5,
                12,
            );
            p(
                &mut rack,
                [x - 4., y, 19.],
                [x - 4., y, 132. + 9. * f64::from(section)],
                1.08,
                8,
            );
        }
    }

    Ok(vec![
        part(
            "network · district rack concrete footings",
            pads,
            [110, 121, 119],
            0.,
            0.92,
        )?,
        part(
            "network · gray-green main stanchions",
            rack,
            [99, 123, 128],
            1.,
            0.46,
        )?,
        part(
            "network · zinc cross ties and pipe clamps",
            braces,
            [149, 160, 169],
            1.,
            0.52,
        )?,
        part(
            "network · separate nickel elbow trim",
            elbows,
            [165, 173, 185],
            1.,
            0.36,
        )?,
        part(
            "network · bright drawn metallic pipe",
            metal,
            [179, 189, 193],
            1.,
            0.28,
        )?,
        part(
            "network · warm copper pipework",
            copper,
            [183, 102, 64],
            1.,
            0.38,
        )?,
        coat(
            part("network · blue enamel lines", blue, [61, 99, 168], 0., 0.44)?,
            0.28,
            0.22,
        )?,
        part(
            "network · pale painted utility lines",
            pale,
            [187, 204, 186],
            0.,
            0.54,
        )?,
        part(
            "network · aged silver insulation sleeves",
            jacket,
            [151, 148, 140],
            1.,
            0.68,
        )?,
        part("network · gunmetal valves", valves, [80, 91, 99], 1., 0.54)?,
        part(
            "network · ochre valve markers",
            indicator,
            [214, 147, 44],
            0.,
            0.56,
        )?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn district_preserves_campus_and_geometry_budget() {
        let n = network("Test").unwrap();
        assert_eq!(n.len(), 11);
        assert_eq!(
            REAR_BANKS * REAR_TIERS * REAR_LINES + 2 * SIDE_SEGMENTS * SIDE_TIERS * SIDE_LINES,
            108
        );
        let count: usize = n.iter().map(|m| m.mesh.triangles.len()).sum();
        assert!((15_000..=55_000).contains(&count), "{count} triangles");
        for m in n {
            for p in &m.mesh.positions {
                assert!(
                    p.x.abs() <= 370. && p.y >= -170. && p.y <= 290. && p.z >= 0. && p.z <= 245.
                );
                assert!(p.x.abs() > 250. || p.y > 150., "inside campus: {}", m.name);
            }
        }
    }
}
