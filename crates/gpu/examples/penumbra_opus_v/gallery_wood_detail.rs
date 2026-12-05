//! Original procedural hardwood joinery/finish sampler, all dimensions in mm.
use super::{R, append, block, coat, quad, solid};
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductMesh;

type V2 = [f64; 2];

fn add_block(dst: &mut Mesh, center: [f64; 3], dimensions: [f64; 3]) {
    append(dst, &block(center, dimensions), Vec3::new(0., 0., 0.));
}

fn pt([x, y]: V2, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// Non-overlapping ribbons in a regular parametric chart. At the edges the
/// offsets smoothly go to zero; y(t) is a monotone function of t.
fn cathedrals(base: [f64; 4], z: f64, variant: usize, reverse: bool, groups: &mut [Mesh; 3]) {
    let [x0, x1, y0, y1] = base;
    let sample = |s: f64, t: f64| {
        let q = if reverse { 1. - s } else { s };
        let shape = match variant {
            // Oak: longer grain and ray-like mild drift.
            0 => (q * 13.4 + t * 8.4).sin() * 0.13 + (q * 5.7 + t * 11.1).sin() * 0.27,
            // Walnut: conspicuous bookmatch flame narrowing toward the seam.
            1 => 0.76 * (q * 3.1 + t * 0.7).sin() - 0.34 + (q * 18. + t * 7.).sin() * 0.065,
            // Maple: finer chatoyant figure, not just another stain of walnut.
            _ => (q * 16.5 + t * 12.).sin() * 0.21 + (q * 31.7 + t * 5.7).sin() * 0.07,
        };
        let boundary = 4. * t * (1. - t);
        [
            x0 + (x1 - x0) * s,
            y0 + (y1 - y0) * (t + 0.086 * boundary * shape),
        ]
    };
    let n = match variant {
        0 => 68,
        1 => 53,
        _ => 87,
    };
    for i in 0..n {
        let a = i as f64 / n as f64;
        let width = (if variant == 1 { 0.26 } else { 0.31 }) + (i % 7) as f64 * 0.045;
        let b = (i as f64 + width) / n as f64;
        for seg in 0..36 {
            let x = seg as f64 / 36.;
            let y = (seg + 1) as f64 / 36.;
            let dst = &mut groups[(i * 7 + i / 5) % 3];
            quad(
                dst,
                [
                    pt(sample(x, a), z),
                    pt(sample(y, a), z),
                    pt(sample(y, b), z),
                    pt(sample(x, b), z),
                ],
            );
        }
    }
}

fn object(
    id: &str,
    title: &str,
    m: Mesh,
    c: [u8; 3],
    rough: f64,
    finish: Option<(f64, f64)>,
) -> R<ProductMesh> {
    let p = solid(&format!("{id} · {title}"), m, c, 0., rough, 1.49)?;
    match finish {
        Some((weight, coat_roughness)) => coat(p, weight, coat_roughness),
        None => Ok(p),
    }
}

pub(super) fn detail(id: &str) -> R<Vec<ProductMesh>> {
    let mut stage = Mesh::default();
    let mut oak = Mesh::default();
    let mut walnut = Mesh::default();
    let mut maple = Mesh::default();
    let mut ply_light = Mesh::default();
    let mut ply_mid = Mesh::default();
    let mut inlays = Mesh::default();
    let mut dark = [Mesh::default(), Mesh::default(), Mesh::default()];
    let mut warm = [Mesh::default(), Mesh::default(), Mesh::default()];
    let mut satin = [Mesh::default(), Mesh::default(), Mesh::default()];

    add_block(&mut stage, [0., 0., 4.], [348., 186., 8.]);
    add_block(&mut oak, [-83.5, 26., 22.], [137., 114., 27.]);
    // Two leaves meet at x=79; the narrow seam exposes dark timber below.
    add_block(&mut walnut, [46.6, 26., 22.5], [63., 114., 28.]);
    add_block(&mut walnut, [112.3, 26., 22.5], [65.4, 114., 28.]);
    // Maple drawer-front prototype on a lower apron; keep figure across x.
    add_block(&mut maple, [-44., -59., 22.], [216., 46., 26.]);
    cathedrals([-151., -16., -30., 82.], 35.54, 0, false, &mut dark);
    cathedrals([15.3, 78.0, -30., 82.], 36.54, 1, false, &mut warm);
    cathedrals([79.7, 144.6, -30., 82.], 36.54, 1, true, &mut warm);
    cathedrals([-151.2, 63.2, -81.4, -36.8], 35.04, 2, false, &mut satin);

    // Lamination stack deliberately projects past the other blocks on the
    // front right. Alternating veneer widths expose real edges and remain
    // separated in z so adjacent faces never share a coplanar interface.
    for i in 0..13 {
        let offset = (i % 3) as f64 * 0.17;
        let layer = if i % 2 == 0 {
            &mut ply_light
        } else {
            &mut ply_mid
        };
        add_block(
            layer,
            [105.5 + offset, -59.2 + offset, 9.20 + i as f64 * 2.50],
            [78. - 2. * offset, 47. - offset, 2.44],
        );
    }
    cathedrals([67.05, 143.40, -81.6, -36.5], 40.50, 2, true, &mut satin);

    // High-contrast dovetail/lozenge inlays read at whole-exhibit distance.
    for k in 0..5 {
        let x = -135. + 45. * k as f64;
        let z = 35.12;
        let [a, b, c, d] = [[x - 7., -60.], [x, -64.], [x + 7., -60.], [x, -56.]];
        quad(&mut inlays, [pt(a, z), pt(b, z), pt(c, z), pt(d, z)]);
    }
    for k in 0..4 {
        let y = 4. + 14. * k as f64;
        let z = 36.61;
        quad(
            &mut inlays,
            [
                pt([74.5, y], z),
                pt([78.9, y - 2.0], z),
                pt([83.3, y], z),
                pt([78.9, y + 2.0], z),
            ],
        );
    }

    // Group similar tones together by finish, preserving a total of 11
    // native material bodies. No external scan or texture dependency.
    let [mut o0, o1, o2] = dark;
    append(&mut o0, &o2, Vec3::new(0., 0., 0.));
    let [mut w0, w1, w2] = warm;
    append(&mut w0, &w2, Vec3::new(0., 0., 0.));
    let [mut m0, m1, m2] = satin;
    append(&mut m0, &m1, Vec3::new(0., 0., 0.));
    append(&mut m0, &m2, Vec3::new(0., 0., 0.));
    Ok(vec![
        solid(
            &format!("{id} · warm charcoal exhibit plinth"),
            stage,
            [53, 52, 48],
            0.,
            0.75,
            1.51,
        )?,
        object(
            id,
            "waxed oak quarter-cut panel",
            oak,
            [170, 112, 62],
            0.49,
            Some((0.28, 0.32)),
        )?,
        object(
            id,
            "oiled black walnut matched leaves",
            walnut,
            [101, 53, 35],
            0.38,
            Some((0.34, 0.26)),
        )?,
        object(
            id,
            "pale natural maple drawer apron",
            maple,
            [219, 175, 124],
            0.48,
            None,
        )?,
        object(
            id,
            "birch ply pale cross-veneers",
            ply_light,
            [222, 178, 119],
            0.59,
            None,
        )?,
        object(
            id,
            "plywood exposed dark alternating plies",
            ply_mid,
            [166, 100, 51],
            0.62,
            None,
        )?,
        object(
            id,
            "ebonized decorative dovetail keys",
            inlays,
            [54, 35, 27],
            0.37,
            None,
        )?,
        object(
            id,
            "oak pores and coarse radial figure",
            o0,
            [127, 75, 38],
            0.54,
            Some((0.23, 0.38)),
        )?,
        object(
            id,
            "oak honey rays",
            o1,
            [196, 129, 72],
            0.48,
            Some((0.20, 0.38)),
        )?,
        object(
            id,
            "walnut bookmatched figure",
            w0,
            [78, 41, 26],
            0.43,
            Some((0.29, 0.31)),
        )?,
        object(
            id,
            "walnut warm fibers",
            w1,
            [128, 72, 48],
            0.42,
            Some((0.27, 0.31)),
        )?,
        object(
            id,
            "maple and birch fine grain",
            m0,
            [193, 145, 97],
            0.49,
            None,
        )?,
    ])
}
