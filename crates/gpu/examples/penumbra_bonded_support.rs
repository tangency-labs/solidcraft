//! Native Wavefront geometry-only proof for a retained glass support patch.
use solidcraft_gpu::wavefront::{
    BondHit, certify_bonded_support, probe_bonded_brass_reference, probe_bonded_native_hits,
};
use solidcraft_render::job::CancelToken;
use std::{error::Error, fs, path::Path};

type Face = [[f64; 3]; 3];
const BOX: [[usize; 3]; 12] = [
    [0, 3, 1],
    [1, 3, 2],
    [4, 5, 7],
    [5, 6, 7],
    [0, 1, 4],
    [1, 5, 4],
    [1, 2, 5],
    [2, 6, 5],
    [2, 3, 6],
    [3, 7, 6],
    [3, 0, 7],
    [0, 4, 7],
];
fn geometry(dx: f64, dz: f64) -> (Vec<Face>, Vec<Face>) {
    let make = |points: [[f64; 2]; 4], lo, hi| {
        BOX.map(|f| {
            f.map(|i| {
                let [x, y] = points[i % 4];
                [x, y, if i < 4 { lo } else { hi }]
            })
        })
    };
    let coarse = make([[0., 0.], [4., 0.], [4., 4.], [0., 4.]], -2., 0.);
    let glass = coarse
        .into_iter()
        .flat_map(|[a, b, c]| {
            let mid = |p: [f64; 3], q: [f64; 3]| std::array::from_fn(|i| (p[i] + q[i]) * 0.5);
            let (m, n, r) = (mid(a, b), mid(b, c), mid(c, a));
            [[a, m, r], [m, b, n], [r, n, c], [m, n, r]]
        })
        .collect();
    let footprint = [[1.5, 0.5], [3.5, 1.5], [2.5, 3.5], [0.5, 2.5]].map(|[x, y]| [x + dx, y]);
    (glass, make(footprint, dz, 2. + dz).to_vec())
}
fn load(path: &Path) -> Result<Vec<Face>, Box<dyn Error>> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > 8 + 100_000 * 72 {
        return Err("invalid or oversized staged mesh".into());
    }
    let bytes = fs::read(path)?;
    let stride = match bytes.get(..8) {
        Some(b"PENCERT1") => 4,
        Some(b"PENWIT01") => 8,
        _ => return Err("invalid staged-mesh header".into()),
    };
    let chunks = bytes[8..].chunks_exact(stride * 9);
    if !chunks.remainder().is_empty() {
        return Err("invalid staged-mesh length".into());
    }
    Ok(chunks
        .map(|raw| {
            std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    let at = (i * 3 + j) * stride;
                    if stride == 4 {
                        f32::from_le_bytes(raw[at..at + 4].try_into().unwrap()) as f64
                    } else {
                        f64::from_le_bytes(raw[at..at + 8].try_into().unwrap())
                    }
                })
            })
        })
        .collect())
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let brass = args.first().is_some_and(|s| s == "--brass-reference");
    let gpu = brass || args.first().is_some_and(|s| s == "--gpu");
    let (a, b) = match if gpu { &args[1..] } else { args.as_slice() } {
        [op] if op == "--synthetic" => geometry(0., 0.),
        [a, b] => (load(Path::new(a))?, load(Path::new(b))?),
        _ => {
            return Err(
                "usage: penumbra_bonded_support [--gpu|--brass-reference] (--synthetic | CLOSED_GLASS EXTRUDED_CARRIER)".into(),
            );
        }
    };
    let bond = certify_bonded_support(&a, &b, &CancelToken::default())?;
    // Only aggregate counts can be shared. No original vertices, orientation,
    // support-plane position, body IDs or per-primitive tags are printed.
    println!(
        "certified_patch: glass_triangles={} carrier_triangles={} glass_patch_primitives={} strict_center_witnesses={} renderer_admitted=false",
        a.len(),
        b.len(),
        bond.bonded_glass_primitive_count(),
        bond.count_verified_center_witnesses()
    );
    if gpu {
        let packed = |mesh: &[Face]| -> Result<Vec<[[f32; 3]; 3]>, Box<dyn Error>> {
            mesh.iter()
                .map(|t| {
                    let v = t.map(|p| p.map(|x| x as f32));
                    if v.map(|p| p.map(f64::from)) != *t {
                        return Err(
                            "GPU bond probe needs exactly representable retained Float32 input"
                                .into(),
                        );
                    }
                    Ok(v)
                })
                .collect()
        };
        let probe = if brass {
            probe_bonded_brass_reference
        } else {
            probe_bonded_native_hits
        };
        println!(
            "native_bond_hit_receipt: {:?}",
            probe(&packed(&a)?, &packed(&b)?, &CancelToken::default())?
        );
    }
    assert_eq!(bond.classify_hit(usize::MAX, [0.; 3]), BondHit::Outside);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_positive_area_bond_and_ordinal_ownership() {
        let (a, b) = geometry(0., 0.);
        let bond = certify_bonded_support(&a, &b, &CancelToken::default()).unwrap();
        assert_eq!(bond.bonded_glass_primitive_count(), 6);
        let classes = (0..a.len())
            .map(|i| bond.classify_hit(i, [1.5, 1.5, 0.]))
            .collect::<Vec<_>>();
        assert_eq!(
            classes.iter().filter(|&&v| v == BondHit::Interior).count(),
            1
        );
        assert!(bond.count_verified_center_witnesses() > 0);
        assert!(
            a.iter()
                .enumerate()
                .any(|(i, _)| bond.classify_hit(i, [2., 2., 0.]) == BondHit::Boundary)
        );
        assert!(
            a.iter()
                .enumerate()
                .all(|(i, _)| bond.classify_hit(i, [1.5, 1.5, 1e-14]) == BondHit::Outside)
        );
    }
    #[test]
    fn rejects_gap_penetration_line_contact_and_broken_carrier() {
        let (a, b) = geometry(0., 0.);
        let t = CancelToken::default();
        for (dx, dz) in [(0., 1e-9), (0., -1e-9), (3.5, 0.), (5., 0.)] {
            assert!(certify_bonded_support(&a, &geometry(dx, dz).1, &t).is_err());
        }
        let mut reversed = b.clone();
        reversed[3].swap(1, 2);
        assert!(certify_bonded_support(&a, &reversed, &t).is_err());
        let mut duplicate = b.clone();
        duplicate[0] = duplicate[1];
        assert!(certify_bonded_support(&a, &duplicate, &t).is_err());
        let mut skew = b.clone();
        skew[3][0][2] += 1e-8;
        assert!(certify_bonded_support(&a, &skew, &t).is_err());
    }
}
