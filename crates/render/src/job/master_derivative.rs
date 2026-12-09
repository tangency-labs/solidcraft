//! Bounded offline derivative of a retained native linear master. No app command.
use super::{CancelToken, ErrorCode, JobError, Result, linear_exr::ExrTask, linear_exr_decode::Decoder};

pub const MAX_DERIVATIVE_PIXELS: usize = 131_072;
const EDGE_RADIUS: usize = 3;

pub struct FilteredDerivative {
    exr: Vec<u8>,
    pixels: Vec<[f32; 4]>,
    protected_pixels: usize,
}
impl FilteredDerivative {
    pub fn exr(&self) -> &[u8] {
        &self.exr
    }
    pub fn pixels(&self) -> &[[f32; 4]] {
        &self.pixels
    }
    pub fn protected_pixels(&self) -> usize {
        self.protected_pixels
    }
}

fn invalid(s: &str) -> JobError {
    JobError::new(ErrorCode::InvalidRequest, s)
}
fn valid_rgb(p: &[f32; 3]) -> bool {
    p.iter().all(|v| v.is_finite() && *v >= 0.)
}

/// Input bytes remain borrowed and untouched. The callback sees only linear RGB,
/// never alpha. The independent result is marked as a filtered derivative, not
/// as a native master accepted by regrade. A failed operation returns no result.
pub fn filter_native_master(
    native: &[u8],
    width: u32,
    height: u32,
    cancel: &CancelToken,
    filter: impl FnOnce([usize; 2], &[[f32; 3]], &CancelToken) -> Result<Vec<[f32; 3]>>,
) -> Result<FilteredDerivative> {
    cancel.check()?;
    let (w, h) = (width as usize, height as usize);
    let Some(n) = w.checked_mul(h) else {
        return Err(invalid("derivative dimensions overflow"));
    };
    if w == 0 || h == 0 || w > 1024 || h > 1024 || n > MAX_DERIVATIVE_PIXELS {
        return Err(invalid("derivative exceeds the bounded 131072-pixel film"));
    }
    let mut dec = Decoder::new(native, width, height, cancel)?;
    while !dec.step(native, cancel)? {}
    let mut pixels = dec.finish()?;
    // The raw master may retain transport radiance outside its coverage.
    // Normalize only the derivative's decoded copy, before RGB reaches the
    // filter. Preserve alpha, partial coverage and already-zero channel bits.
    let mut rgb = Vec::with_capacity(n);
    for pixel in &mut pixels {
        if pixel[3] == 0. {
            for channel in &mut pixel[..3] {
                if *channel != 0. {
                    *channel = 0.;
                }
            }
        }
        rgb.push([pixel[0], pixel[1], pixel[2]]);
    }
    let output = filter([w, h], &rgb, cancel)?;
    cancel.check()?;
    if output.len() != n || output.iter().any(|rgb| !valid_rgb(rgb)) {
        return Err(invalid("filter returned invalid linear RGB"));
    }
    drop(rgb);
    // Offset-local max expansion in two linear sweeps over ±3 columns/rows.
    // Exact where coverage is incomplete. Do not mix display background into filtering.
    let mut row_protected = vec![false; n];
    for y in 0..h {
        cancel.check()?;
        for x in 0..w {
            row_protected[y * w + x] = (x.saturating_sub(EDGE_RADIUS)..=(x + EDGE_RADIUS).min(w - 1)).any(|k| pixels[y * w + k][3] < 1.);
        }
    }
    let mut protected = 0;
    for y in 0..h {
        cancel.check()?;
        for x in 0..w {
            let at = y * w + x;
            if (y.saturating_sub(EDGE_RADIUS)..=(y + EDGE_RADIUS).min(h - 1)).any(|k| row_protected[k * w + x]) {
                protected += 1;
            } else {
                pixels[at][..3].copy_from_slice(&output[at]);
            }
        }
    }
    drop(output);
    drop(row_protected);
    let mut exr = ExrTask::new_filtered(width, height, pixels, cancel.clone())?;
    while !exr.step(4)? {}
    let (bytes, pixels) = exr.finish()?;
    Ok(FilteredDerivative { exr: bytes, pixels, protected_pixels: protected })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source() -> Vec<u8> {
        let mut p = vec![[1., 0.5, -0., 1.]; 121];
        p[60] = [0.4, 0.2, -0., 0.5];
        let mut exr = ExrTask::new(11, 11, p, CancelToken::default()).unwrap();
        assert!(exr.step(11).unwrap());
        exr.finish().unwrap().0
    }
    #[test]
    fn exact_alpha_and_guard_or_changes_only_rgb() {
        let src = source();
        let unchanged = src.clone();
        let c = CancelToken::default();
        let d = filter_native_master(&src, 11, 11, &c, |size, rgb, _| {
            assert_eq!(size, [11, 11]);
            assert_eq!(rgb[60], [0.4, 0.2, -0.]);
            Ok(vec![[3., 2., 1.]; 121])
        })
        .unwrap();
        assert_eq!(src, unchanged);
        assert_eq!(d.protected_pixels(), 49);
        assert_eq!(d.pixels()[60].map(f32::to_bits), [0.4_f32, 0.2, -0., 0.5].map(f32::to_bits));
        assert_eq!(d.pixels()[0], [3., 2., 1., 1.]);
        assert!(Decoder::new(d.exr(), 11, 11, &c).is_err());
    }
    #[test]
    fn invalid_source_or_cancellation_does_not_run_backend() {
        let src = source();
        let c = CancelToken::default();
        for (x, w, h) in [(&src[..src.len() - 1], 11, 11), (&src[..], 1024, 1024), (&src[..], 0, 1)] {
            assert!(filter_native_master(x, w, h, &c, |_, _, _| panic!("called backend")).is_err());
        }
        c.cancel();
        assert!(filter_native_master(&src, 11, 11, &c, |_, _, _| panic!("called backend")).is_err());
    }
    #[test]
    fn zero_coverage_transport_is_removed_only_from_the_derivative() {
        let c = CancelToken::default();
        let pixel = [1., -0., 0.25, -0.];
        let associated = [0.0_f32, -0., 0., -0.];
        let mut raw = ExrTask::new(1, 1, vec![pixel], c.clone()).unwrap();
        assert!(raw.step(1).unwrap());
        let source = raw.finish().unwrap().0;
        let unchanged = source.clone();
        let result = filter_native_master(&source, 1, 1, &c, |size, rgb, _| {
            assert_eq!(size, [1, 1]);
            assert_eq!(rgb[0].map(f32::to_bits), [0.0_f32, -0., 0.].map(f32::to_bits));
            Ok(vec![[1.; 3]])
        })
        .unwrap();
        assert_eq!(result.protected_pixels(), 1);
        assert_eq!(result.pixels()[0].map(f32::to_bits), associated.map(f32::to_bits));
        assert_eq!(source, unchanged);
        let mut dec = Decoder::new(&source, 1, 1, &c).unwrap();
        assert!(dec.step(&source, &c).unwrap());
        assert_eq!(dec.finish().unwrap()[0].map(f32::to_bits), pixel.map(f32::to_bits));
    }
    #[test]
    fn zero_coverage_accepts_signed_zero_and_keeps_its_bits() {
        let c = CancelToken::default();
        let pixel = [-0., 0., -0., -0.];
        let mut raw = ExrTask::new(1, 1, vec![pixel], c.clone()).unwrap();
        assert!(raw.step(1).unwrap());
        let source = raw.finish().unwrap().0;
        let result = filter_native_master(&source, 1, 1, &c, |size, rgb, _| {
            assert_eq!(size, [1, 1]);
            assert_eq!(rgb[0].map(f32::to_bits), [-0.0_f32, 0., -0.].map(f32::to_bits));
            Ok(vec![[1.; 3]])
        })
        .unwrap();
        assert_eq!(result.protected_pixels(), 1);
        assert_eq!(result.pixels()[0].map(f32::to_bits), pixel.map(f32::to_bits));
    }
    #[test]
    fn invalid_backend_or_cancellation_returns_no_derivative() {
        let src = source();
        let c = CancelToken::default();
        assert!(filter_native_master(&src, 11, 11, &c, |_, _, _| Ok(vec![])).is_err());
        assert!(filter_native_master(&src, 11, 11, &c, |_, _, _| Ok(vec![[f32::NAN; 3]; 121])).is_err());
        assert!(
            filter_native_master(&src, 11, 11, &c, |_, _, cancel| {
                cancel.cancel();
                Ok(vec![[1.; 3]; 121])
            })
            .is_err()
        );
    }
}
