//! Offline structural check of a staged native GPU geometry/BVH bundle.
//! The caller owns the immutable geometry revision, material authorization,
//! and camera binding. This is diagnostic; no buffers are uploaded here.
use std::collections::BTreeMap;

const TRI: usize = 144;
const NODE: usize = 32;

fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
}
fn f(b: &[u8], i: usize) -> f32 {
    f32::from_bits(word(b, i))
}
fn subset(a: &[u8], b: &[u8]) -> bool {
    (0..3).all(|k| f(a, k) >= f(b, k) && f(a, 4 + k) <= f(b, 4 + k))
}
fn inspect(g: &[u8], b: &[u8], sidecar: &[u8]) -> (usize, usize, usize) {
    assert!(!g.is_empty() && g.len() % TRI == 0 && g.len() / TRI <= 1_250_000);
    assert!(!b.is_empty() && b.len() % NODE == 0 && b.len() / NODE <= 2 * g.len() / TRI);
    assert!(!sidecar.is_empty() && sidecar.len() % 16 == 0 && sidecar.len() / 16 <= 8192);
    let tris = g.chunks_exact(TRI).collect::<Vec<_>>();
    let nodes = b.chunks_exact(NODE).collect::<Vec<_>>();
    let mut reached = vec![false; nodes.len()];
    let mut covered = vec![false; tris.len()];
    let mut stack = vec![0];
    let mut leaves = 0;
    while let Some(i) = stack.pop() {
        let n = nodes[i];
        assert!(
            !std::mem::replace(&mut reached[i], true),
            "cyclic/shared BVH node"
        );
        assert!(
            (0..3)
                .all(|j| f(n, j).is_finite() && f(n, 4 + j).is_finite() && f(n, j) <= f(n, 4 + j)),
            "invalid node AABB"
        );
        let (start, count) = (word(n, 3) as usize, word(n, 7) as usize);
        if count == 0 {
            assert!(
                start > i && start + 1 < nodes.len(),
                "invalid node child pair"
            );
            assert!(
                subset(nodes[start], n) && subset(nodes[start + 1], n),
                "parent does not enclose child"
            );
            stack.extend([start, start + 1]);
        } else {
            assert!(
                count <= 4 && start + count <= tris.len(),
                "invalid BVH leaf"
            );
            leaves += 1;
            for k in start..start + count {
                assert!(
                    !std::mem::replace(&mut covered[k], true),
                    "duplicate BVH primitive"
                );
                for v in [0, 4, 8] {
                    assert!(
                        (0..3)
                            .all(|j| f(tris[k], v + j) >= f(n, j)
                                && f(tris[k], v + j) <= f(n, 4 + j)),
                        "leaf does not enclose primitive"
                    );
                }
            }
        }
    }
    assert!(
        reached.iter().all(|v| *v) && covered.iter().all(|v| *v),
        "incomplete BVH"
    );
    let records = sidecar
        .chunks_exact(16)
        .map(|p| {
            let [a, b, patch, medium] = std::array::from_fn(|i| word(p, i));
            (a, [b, patch, medium])
        })
        .collect::<Vec<_>>();
    assert!(
        records.windows(2).all(|p| p[0].0 < p[1].0),
        "unordered/duplicate mates"
    );
    let reverse = records.iter().copied().collect::<BTreeMap<_, _>>();
    for &(a, [b, patch, medium]) in &records {
        assert!(
            a != b
                && (a as usize) < tris.len()
                && (b as usize) < tris.len()
                && patch > 0
                && medium > 0
        );
        assert_eq!(
            reverse.get(&b),
            Some(&[a, patch, medium]),
            "nonreciprocal mate"
        );
        assert_eq!(f(tris[a as usize], 31), (b + 1) as f32, "stale packed slot");
        assert_eq!(f(tris[b as usize], 31), (a + 1) as f32, "stale packed mate");
    }
    let bound_count = tris.iter().filter(|t| f(t, 31) > 0.0).count();
    assert_eq!(bound_count, records.len(), "unaccounted packed mate");
    (nodes.len(), leaves, records.len())
}

fn main() {
    let a = std::env::args_os()
        .skip(1)
        .map(|p| std::fs::read(p).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(a.len(), 3);
    let (nodes, leaves, mates) = inspect(&a[0], &a[1], &a[2]);
    println!(r#"{{"nodes":{nodes},"leaves":{leaves},"mate_records":{mates}}}"#);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn small() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let o = 1.0_f32.to_bits();
        let mut g = [0u32; 72];
        g[4] = o;
        g[9] = o;
        g[31] = 2.0_f32.to_bits();
        g[36 + 1] = o;
        g[36 + 4] = o;
        g[36 + 31] = o;
        (
            bytes(&g),
            bytes(&[0, 0, 0, 0, o, o, 0, 2]),
            bytes(&[0, 1, 1, 2, 1, 0, 1, 2]),
        )
    }

    #[test]
    fn valid_closed_pair_covers_both_primitive_slots() {
        let (g, b, s) = small();
        assert_eq!(inspect(&g, &b, &s), (1, 1, 2));
    }

    #[test]
    fn lost_primitive_refuses() {
        let (g, mut b, s) = small();
        b[28] = 1;
        assert!(std::panic::catch_unwind(|| inspect(&g, &b, &s)).is_err());
    }

    #[test]
    fn stale_slot_and_nonreciprocity_refuse() {
        let (mut g, b, mut s) = small();
        g[31 * 4..31 * 4 + 4].fill(0);
        assert!(std::panic::catch_unwind(|| inspect(&g, &b, &s)).is_err());
        let (g, b, _) = small();
        s[16 + 4] = 1;
        assert!(std::panic::catch_unwind(|| inspect(&g, &b, &s)).is_err());
    }
}
