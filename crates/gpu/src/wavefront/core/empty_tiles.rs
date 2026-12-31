//! Experimental TiledFinal fast path for opaque scenes. A primary miss has
//! zero radiance and zero coverage in the premultiplied master. The packed BVH
//! rejects rays missing the packed root before testing triangles.
//! Check the entire pixel footprint, never infer emptiness from early samples.
use super::super::OPTICAL_VOLUME_CAP;

const WINDOW: usize = 9 * 16 + OPTICAL_VOLUME_CAP * 9 * 16;
const UPPER: usize = WINDOW + 16 + 40 * 16;
const CAMERA_BYTES: usize = UPPER + 16;
const MARGIN: f64 = 1.0 / 2048.0;

#[derive(Clone, Copy)]
pub(super) struct Bounds {
    lo: [f64; 3],
    hi: [f64; 3],
}

fn word(bytes: &[u8], slot: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(slot..slot + 4)?.try_into().ok()?))
}

fn scalar(bytes: &[u8], slot: usize) -> Option<f64> {
    let v = f64::from(f32::from_bits(word(bytes, slot)?));
    (v.is_finite() && v.abs() <= 1e9).then_some(v)
}

fn vector(bytes: &[u8], offset: usize) -> Option<[f64; 3]> {
    Some([scalar(bytes, offset)?, scalar(bytes, offset + 4)?, scalar(bytes, offset + 8)?])
}

impl Bounds {
    pub(super) fn root(nodes: &[u8]) -> Option<Self> {
        let lo = vector(nodes, 0)?;
        let hi = vector(nodes, 16)?;
        (nodes.len() >= 32 && (0..3).all(|k| lo[k] <= hi[k])).then_some(Self { lo, hi })
    }

    pub(super) fn empty(self, camera: &[u8], pixels: u32) -> Option<[u32; 4]> {
        // Require the registered opaque, full-film camera ABI. Pinhole
        // and orthographic only. The display backplate is applied later.
        if camera.len() != CAMERA_BYTES
            || !camera[128..WINDOW].iter().all(|&b| b == 0)
            // A camera-only receiver can shadow even a primary miss.
            // Recheck on every reset, including the upper optical flags.
            || !camera[UPPER..].iter().all(|&b| b == 0)
            || scalar(camera, 76)? != 0.0 // auxiliary film plane
            || scalar(camera, 108)? != 1.0
            || scalar(camera, 92)? != 0.0
            || scalar(camera, 44)? != 0.0
        {
            return None;
        }
        let perspective = match scalar(camera, 12)? {
            0.0 => false,
            1.0 => true,
            _ => return None,
        };
        let w = word(camera, 112)?;
        let h = word(camera, 116)?;
        let width = word(camera, WINDOW)?;
        let height = word(camera, WINDOW + 4)?;
        let x = word(camera, WINDOW + 8)?;
        let y = word(camera, WINDOW + 12)?;
        if w.checked_mul(h)? != pixels || pixels == 0 || width > 16384 || height > 16384 || x.checked_add(w)? > width || y.checked_add(h)? > height {
            return None;
        }
        let eye = vector(camera, 0)?;
        let right = vector(camera, 16)?;
        let up = vector(camera, 32)?;
        let back = vector(camera, 48)?;
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        if (dot(back, back) - 1.0).abs() > 0.001 || dot(back, right).abs() + dot(back, up).abs() > 0.01 {
            return None;
        }
        // Exact full-pixel endpoints include jitter from either generator.
        let u = (f64::from(x) + f64::from(x + w)) / f64::from(width) - 1.0;
        let v = 1.0 - (f64::from(y) + f64::from(y + h)) / f64::from(height);
        let du = f64::from(w) / f64::from(width);
        let dv = f64::from(h) / f64::from(height);
        let mut near = 0.0_f64;
        let mut far = f64::INFINITY;
        for k in 0..3 {
            let offset = right[k] * u + up[k] * v;
            let radius = right[k].abs() * du + up[k].abs() * dv;
            // Expand f32 projection, slab and direction ranges in f64.
            // Directions need not be normalized: any positive scaling
            // yields the same half-ray. Ignore all axis correlations.
            let uv_pad = MARGIN * (1.0 + right[k].abs() + up[k].abs());
            let world_pad = MARGIN * (1.0 + eye[k].abs() + self.lo[k].abs() + self.hi[k].abs());
            let (o, o_radius, d, d_radius) = if perspective {
                (eye[k], world_pad, offset - back[k], radius + uv_pad)
            } else {
                (eye[k] + offset, world_pad + radius + uv_pad, -back[k], MARGIN)
            };
            // For a possible hit, t >= 0 has to satisfy both inequalities
            // on every axis. Never divide by an interval containing zero.
            // (d + d_radius) * t >= lo - (o + o_radius)
            // (d_radius - d) * t >= (o - o_radius) - hi
            for (slope, bound) in [(d + d_radius, self.lo[k] - o - o_radius), (d_radius - d, o - self.hi[k] - o_radius)] {
                if slope > 0.0 {
                    near = near.max(bound / slope);
                } else if slope < 0.0 {
                    far = far.min(bound / slope);
                } else if bound > 0.0 {
                    return Some([x, y, w, h]);
                }
            }
        }
        (far < near).then_some([x, y, w, h])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_u(b: &mut [u8], slot: usize, n: u32) {
        b[slot..slot + 4].copy_from_slice(&n.to_le_bytes());
    }
    fn set_f(b: &mut [u8], slot: usize, v: f32) {
        set_u(b, slot, v.to_bits());
    }
    fn view(perspective: bool, side: u32, tile: [u32; 4]) -> Vec<u8> {
        let mut b = vec![0; CAMERA_BYTES];
        for (i, v) in [(8, 2.), (12, if perspective { 1. } else { 0. }), (16, 1.), (36, 1.), (56, 1.), (108, 1.)] {
            set_f(&mut b, i, v);
        }
        let [x, y, w, h] = tile;
        for (i, n) in [(112, w), (116, h), (WINDOW, side), (WINDOW + 4, side), (WINDOW + 8, x), (WINDOW + 12, y)] {
            set_u(&mut b, i, n);
        }
        b
    }

    #[test]
    fn floor_extending_beyond_the_product_keeps_its_shadow_tiles() {
        let product = Bounds { lo: [-0.5, -0.5, 0.], hi: [0.5, 0.5, 0.5] };
        let with_floor = Bounds { lo: [-2., -2., -0.1], hi: [2., 2., 0.5] };
        let tile = view(false, 1024, [900, 512, 64, 64]);
        assert!(product.empty(&tile, 4096).is_some());
        assert!(with_floor.empty(&tile, 4096).is_none());
    }

    #[test]
    fn empty_tiles_recheck_boundaries_and_partial_resets() {
        let root = Bounds { lo: [-0.5, -0.5, 0.], hi: [0.5, 0.5, 0.] };
        for perspective in [false, true] {
            let start = if perspective { 384 } else { 256 };
            for x in [start - 1, start, 511, 512, 1024 - start] {
                assert!(root.empty(&view(perspective, 1024, [x, 512, 1, 1]), 1).is_none());
            }
            for tile in [[0, 0, 128, 128], [1023, 1023, 1, 1], [800, 0, 224, 1], [0, 312, 128, 200]] {
                assert_eq!(root.empty(&view(perspective, 1024, tile), tile[2] * tile[3]), Some(tile));
            }
            assert!(root.empty(&view(perspective, 1024, [0, 0, 1024, 1024]), 1024 * 1024).is_none());
        }
    }

    #[test]
    fn empty_tiles_recheck_receiver_and_auxiliary_planes_on_every_window() {
        let root = Bounds { lo: [-0.5, -0.5, 0.], hi: [0.5, 0.5, 0.] };
        let tile = [1023, 1023, 1, 1];
        let ordinary = view(false, 1024, tile);
        let mut receiver = ordinary.clone();
        // An extended camera may contain an implicit shadow plane.
        // Fail closed even when the product itself misses this tile.
        receiver.resize(CAMERA_BYTES + 7 * 32 + 16, 0);
        let offset = receiver.len() - 48;
        for (i, v) in [0., 0., -1., 0., 5., 6., 0.375, 1.].into_iter().enumerate() {
            set_f(&mut receiver, offset + 4 * i, v);
        }
        assert_eq!(root.empty(&ordinary, 1), Some(tile));
        assert!(root.empty(&receiver, 1).is_none());
        assert!(root.empty(&view(false, 1024, [512, 512, 1, 1]), 1).is_none());
        for slot in [76, UPPER, UPPER + 4, UPPER + 8, UPPER + 12] {
            let mut camera = ordinary.clone();
            set_f(&mut camera, slot, 1.);
            assert!(root.empty(&camera, 1).is_none(), "{slot}");
        }
        assert_eq!(root.empty(&ordinary, 1), Some(tile));
    }

    #[test]
    fn empty_tiles_decline_unrecognized_inputs() {
        let mut nodes = [0; 32];
        assert!(Bounds::root(&nodes[..31]).is_none());
        let root = Bounds::root(&nodes).unwrap();
        for bad in [1.0, f32::NAN, f32::INFINITY] {
            set_f(&mut nodes, 0, bad);
            assert!(Bounds::root(&nodes).is_none());
        }
        let b = view(true, 4096, [4095, 4095, 1, 1]);
        assert!(root.empty(&b, 1).is_some());
        assert!(root.empty(&b[..CAMERA_BYTES - 1], 1).is_none());
        assert!(root.empty(&b, 2).is_none());
        for (slot, word) in
            [(0, f32::NAN.to_bits()), (12, 4), (92, 1), (44, 1), (108, 0), (56, 0), (128, 1), (136, 1), (144, 1), (WINDOW, 0), (WINDOW + 8, u32::MAX)]
        {
            let mut changed = b.clone();
            set_u(&mut changed, slot, word);
            assert!(root.empty(&changed, 1).is_none(), "{slot}");
        }
    }

    // Replay the scalar f32 primary shader at a grid of subpixel locations
    // including the complete tile boundary. Compare to the original slabs.
    #[test]
    fn empty_tiles_rotated_frusta_keep_all_sampled_root_crossings() {
        let root = Bounds { lo: [-0.63, -0.19, -0.23], hi: [0.52, 0.36, 0.41] };
        let mut culled = 0;
        let mut live = 0;
        for perspective in [false, true] {
            for i in 0..24 {
                let (s, c) = (std::f32::consts::TAU * i as f32 / 24.).sin_cos();
                let eye = [s * 2.4, 0.05, c * 2.4];
                let right = [c, 0., -s];
                let back = [s, 0., c];
                for y in 0..12 {
                    for x in 0..12 {
                        let mut b = view(perspective, 768, [64 * x, 64 * y, 64, 64]);
                        for (offset, basis) in [(0, eye), (16, right), (48, back)] {
                            for (k, v) in basis.into_iter().enumerate() {
                                set_f(&mut b, offset + 4 * k, v);
                            }
                        }
                        let rejected = root.empty(&b, 4096).is_some();
                        culled += u32::from(rejected);
                        for j in 0..=16 {
                            for k in 0..=16 {
                                let u = (x * 64 + k * 4) as f32 / 768. * 2. - 1.;
                                let v = 1. - (y * 64 + j * 4) as f32 / 768. * 2.;
                                let mut o = eye;
                                let mut d = back.map(|z| -z);
                                let delta = [u * right[0], v, u * right[2]];
                                if perspective {
                                    for a in 0..3 {
                                        d[a] += delta[a];
                                    }
                                    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                                    d = d.map(|z| z / len);
                                } else {
                                    for a in 0..3 {
                                        o[a] += delta[a];
                                    }
                                }
                                let (mut n, mut f) = (0.0_f32, f32::INFINITY);
                                for a in 0..3 {
                                    let lo = root.lo[a] as f32;
                                    let hi = root.hi[a] as f32;
                                    if d[a] == 0.0 {
                                        if o[a] < lo || o[a] > hi {
                                            f = -1.;
                                        }
                                    } else {
                                        let l = (lo - o[a]) / d[a];
                                        let h = (hi - o[a]) / d[a];
                                        n = n.max(l.min(h));
                                        f = f.min(l.max(h));
                                    }
                                }
                                if f >= n {
                                    live += 1;
                                    assert!(!rejected, "{perspective} {i} {x} {y} {u} {v}");
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(culled > 3000 && live > 50000, "{culled} {live}");
    }
}
