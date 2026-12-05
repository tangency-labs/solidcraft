//! Strict readback decoder for per-pixel native sample audit lanes.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AuditCounts {
    pub pixels: usize,
    pub optical: usize,
    pub nonfinite: usize,
    pub sample: usize,
    pub alpha: usize,
    pub overflow: usize,
    pub unknown: usize,
}

fn number(bytes: &[u8], slot: usize) -> Option<u32> {
    let v = f32::from_le_bytes(bytes.get(slot * 4..slot * 4 + 4)?.try_into().ok()?);
    if v >= 0.0 && v <= 65535.0 && (v as u32) as f32 == v {
        Some(v as u32)
    } else {
        None
    }
}

pub fn audit(bytes: &[u8], pixels: usize, expected: u32) -> Option<AuditCounts> {
    if pixels == 0 || pixels.checked_mul(16)? != bytes.len() || expected == 0 || expected > 65535 {
        return None;
    }
    let mut result = AuditCounts {
        pixels,
        ..Default::default()
    };
    for r in bytes.chunks_exact(16) {
        let n = number(r, 0)?;
        let ray_flags = number(r, 1)?;
        let film_flags = number(r, 2)?;
        if number(r, 3)? != 0 {
            return None;
        }
        result.optical += usize::from(ray_flags & 0x7c != 0);
        result.overflow += usize::from(ray_flags & 3 != 0);
        result.nonfinite += usize::from(film_flags & 1 != 0);
        result.alpha += usize::from(film_flags & 2 != 0);
        result.sample += usize::from(n != expected || film_flags & 4 != 0);
        result.unknown += usize::from(ray_flags & !0x7f != 0 || film_flags & !7 != 0);
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(w: &[[f32; 4]]) -> Vec<u8> {
        w.iter().flatten().flat_map(|x| x.to_le_bytes()).collect()
    }
    #[test]
    fn genuine_count_is_required_for_every_pixel() {
        let data = bytes(&[[64., 0., 0., 0.], [64., 0., 0., 0.], [63., 0., 0., 0.]]);
        let a = audit(&data, 3, 64).unwrap();
        assert_eq!(a.pixels, 3);
        assert_eq!(a.sample, 1);
        assert!(audit(&data, 2, 64).is_none());
    }
    #[test]
    fn sticky_values_and_diagnostic_flags_are_independent() {
        let data = bytes(&[
            [64., 4., 0., 0.],
            [64., 1., 1., 0.],
            [64., 0., 2., 0.],
            [64., 128., 12., 0.],
        ]);
        let a = audit(&data, 4, 64).unwrap();
        assert_eq!(
            (
                a.optical,
                a.overflow,
                a.nonfinite,
                a.alpha,
                a.sample,
                a.unknown
            ),
            (1, 1, 1, 1, 1, 1)
        );
    }
    #[test]
    fn invalid_numeric_data_cannot_report_zero_failures() {
        for v in [f32::NAN, f32::INFINITY, 1.5, -1.] {
            assert!(audit(&bytes(&[[64., v, 0., 0.]]), 1, 64).is_none());
        }
    }
}
