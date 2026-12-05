//! Rebind an already certified CAD contact through the native BVH permutation.
//! No axial tolerance, material inference, or shading authorization lives here.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct FacetIdentity {
    pub occurrence: u32,
    pub vertices: [[u32; 3]; 3],
    pub ior_bits: u32,
}

#[derive(Clone, Copy)]
pub(super) struct ContactPair {
    pub interface: u32,
    pub glass: (u32, FacetIdentity), // immutable capture ordinal and authorized identity
    pub metal: (u32, FacetIdentity),
}

fn opposite(a: [[u32; 3]; 3], b: [[u32; 3]; 3]) -> bool {
    let a = a.map(|p| p.map(zero_key));
    let mut b = b.map(|p| p.map(zero_key));
    b.reverse();
    a[0] != a[1]
        && a[0] != a[2]
        && a[1] != a[2]
        && (0..3).any(|k| a.iter().enumerate().all(|(i, v)| *v == b[(i + k) % 3]))
}

fn zero_key(v: u32) -> u32 {
    if v & 0x7fff_ffff == 0 { 0 } else { v }
}

fn finite(p: FacetIdentity) -> bool {
    p.occurrence != 0
        && p.vertices
            .into_iter()
            .flatten()
            .all(|u| f32::from_bits(u).is_finite())
}

/// Returns sparse sorted GPU records [current slot, mate slot, interface,
/// incident glass occurrence]. The input order is exactly native slot order.
/// A stale capture, non-reciprocal mapping or out-of-domain pair fails closed.
pub(super) fn remap(
    n: usize,
    order: impl IntoIterator<Item = (u32, FacetIdentity)>,
    pairs: &[ContactPair],
) -> Result<Vec<[u32; 4]>, &'static str> {
    if n == 0 || u32::try_from(n).is_err() || pairs.is_empty() || pairs.len() > 4096 {
        return Err("invalid bonded layout budget");
    }
    let mut pending = BTreeMap::new();
    let mut faces = BTreeSet::new();
    let mut interface_media = BTreeMap::new();
    for p in pairs {
        let ((ai, a), (bi, b)) = (p.glass, p.metal);
        let mut triangle = a.vertices.map(|p| p.map(zero_key));
        triangle.sort();
        if p.interface == 0
            || ai == bi
            || ai as usize >= n
            || bi as usize >= n
            || !finite(a)
            || !finite(b)
            || a.occurrence == b.occurrence
            || !(1.0..=4.0).contains(&f32::from_bits(a.ior_bits))
            || f32::from_bits(b.ior_bits) != 0.0
            || !opposite(a.vertices, b.vertices)
            || !faces.insert((a.occurrence, b.occurrence, triangle))
        {
            return Err("invalid exact bonded facet");
        }
        let media = (a.occurrence, b.occurrence, a.ior_bits);
        if interface_media
            .insert(p.interface, media)
            .is_some_and(|old| old != media)
        {
            return Err("bonded interface changes material ownership");
        }
        if pending
            .insert(ai, (a, bi, p.interface, a.occurrence))
            .is_some()
            || pending
                .insert(bi, (b, ai, p.interface, a.occurrence))
                .is_some()
        {
            return Err("capture facet has multiple mates");
        }
    }
    let mut slots = BTreeMap::new();
    let mut seen: Vec<bool> = Vec::new();
    seen.try_reserve_exact(n)
        .map_err(|_| "bonded layout allocation")?;
    seen.resize(n, false);
    let mut length = 0;
    for (i, (capture, identity)) in order.into_iter().enumerate() {
        let alive = seen
            .get_mut(capture as usize)
            .ok_or("bad capture ordinal")?;
        if i >= n || std::mem::replace(alive, true) {
            return Err("not a layout permutation");
        }
        length += 1;
        if let Some((declared, mate, interface, medium)) = pending.remove(&capture) {
            if identity != declared {
                return Err("stale bonded facet or material role");
            }
            slots.insert(capture, (i as u32, mate, interface, medium));
        }
    }
    if length != n || !pending.is_empty() {
        return Err("layout lost an authorized facet");
    }
    let mut out = Vec::new();
    out.try_reserve_exact(slots.len())
        .map_err(|_| "bonded record allocation")?;
    for (capture, (slot, mate, interface, medium)) in &slots {
        let &(other, back, patch, occupied) = slots.get(mate).ok_or("missing reciprocal mate")?;
        if back != *capture || patch != *interface || occupied != *medium || other == *slot {
            return Err("nonreciprocal bonded layout");
        }
        out.push([*slot, other, *interface, *medium]);
    }
    out.sort_unstable_by_key(|r| r[0]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn facet(occurrence: u32, glass: bool, flip: bool) -> FacetIdentity {
        let e = 1.0_f32.to_bits();
        let mut vertices = [[0, 0, 0], [e, 0, 0], [0, e, 0]];
        if flip {
            vertices.reverse();
        }
        FacetIdentity {
            occurrence,
            vertices,
            ior_bits: if glass { 1.5_f32.to_bits() } else { 0 },
        }
    }
    #[test]
    fn exact_reciprocal_on_both_orders() {
        let (g, m, x) = (
            facet(1, true, false),
            facet(2, false, true),
            facet(3, false, false),
        );
        let p = ContactPair {
            interface: 9,
            glass: (0, g),
            metal: (1, m),
        };
        let d = remap(3, [(2, x), (0, g), (1, m)], &[p]).unwrap();
        assert_eq!(d, [[1, 2, 9, 1], [2, 1, 9, 1]]);
        let d = remap(3, [(1, m), (2, x), (0, g)], &[p]).unwrap();
        assert_eq!(d, [[0, 2, 9, 1], [2, 0, 9, 1]]);
    }
    #[test]
    fn stale_wrong_and_missing_authority_fail() {
        let (g, m, x) = (
            facet(1, true, false),
            facet(2, false, true),
            facet(3, false, false),
        );
        let p = ContactPair {
            interface: 9,
            glass: (0, g),
            metal: (1, m),
        };
        assert!(remap(3, [(0, g), (1, m), (1, m)], &[p]).is_err());
        assert!(remap(3, [(0, g), (1, m)], &[p]).is_err());
        assert!(remap(3, [(0, g), (1, x), (2, m)], &[p]).is_err());
        assert!(remap(3, [(0, g), (1, m), (2, x)], &[p, p]).is_err());
        let mut moved = m;
        moved.vertices[0][0] = 1e-8_f32.to_bits();
        assert!(
            remap(
                3,
                [(0, g), (1, moved), (2, x)],
                &[ContactPair {
                    metal: (1, moved),
                    ..p
                }]
            )
            .is_err()
        );
    }
}
