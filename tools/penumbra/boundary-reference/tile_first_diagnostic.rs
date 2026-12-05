//! Readback for an opt-in first-diagnostic ordinal stored in the fourth audit lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub pixel: usize,
    /// Zero-based sample pass, distinct from path bounce depth.
    pub pass: u16,
    /// Sticky union of all ray flags over this pixel's passes.
    pub ray_flags: u16,
    /// Sticky union of all film flags over this pixel's passes.
    pub film_flags: u16,
}

fn word(bytes: &[u8]) -> Option<u16> {
    let v = f32::from_le_bytes(bytes.try_into().ok()?);
    if v.is_finite() && v >= 0. && v <= 65535. && v.fract() == 0. {
        Some(v as u16)
    } else {
        None
    }
}

pub fn decode(bytes: &[u8], pixels: usize, passes: u16) -> Option<Vec<Fault>> {
    if pixels == 0 || passes == 0 || pixels.checked_mul(16)? != bytes.len() {
        return None;
    }
    let mut faults = vec![];
    for (pixel, lane) in bytes.chunks_exact(16).enumerate() {
        let count = word(&lane[0..4])?;
        let ray_flags = word(&lane[4..8])?;
        let film_flags = word(&lane[8..12])?;
        let first = word(&lane[12..16])?;
        if count != passes || first > count || (first != 0) != (ray_flags | film_flags != 0) {
            return None;
        }
        if first != 0 {
            faults.push(Fault {
                pixel,
                pass: first - 1,
                ray_flags,
                film_flags,
            });
        }
    }
    Some(faults)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(w: &[[f32; 4]]) -> Vec<u8> {
        w.iter().flatten().flat_map(|x| x.to_le_bytes()).collect()
    }
    #[test]
    fn distinguishes_clean_first_and_last_pass() {
        let p = bytes(&[[64., 0., 0., 0.], [64., 8., 4., 1.], [64., 16., 0., 64.]]);
        assert_eq!(
            decode(&p, 3, 64).unwrap(),
            [
                Fault {
                    pixel: 1,
                    pass: 0,
                    ray_flags: 8,
                    film_flags: 4
                },
                Fault {
                    pixel: 2,
                    pass: 63,
                    ray_flags: 16,
                    film_flags: 0
                },
            ]
        );
    }

    #[test]
    fn refuses_false_clean_and_missing_or_impossible_ordinal() {
        for p in [
            [64., 8., 0., 0.],
            [64., 0., 0., 1.],
            [64., 8., 0., 65.],
            [63., 0., 0., 0.],
            [64., 0., 0., f32::NAN],
            [64., 4., 0., 1.5],
        ] {
            assert!(decode(&bytes(&[p]), 1, 64).is_none());
        }
    }
}
