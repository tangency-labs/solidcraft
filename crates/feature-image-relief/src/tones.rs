//! How an image's greys are read before it is laid: blurred, then spread between a black and a
//! white level, or cut in two at a threshold.

use std::borrow::Cow;

use cad_geom::det;

use crate::Grey;

/// A blur narrower than this many pixels changes no level by as much as an eight-bit step.
const NO_BLUR: f64 = 0.05;

/// How the greys of an image are read, its levels from 0 (black) to 1 (white).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tones {
    /// The blur's radius on the model (mm), its standard deviation: specks and grain about as
    /// small go. Done first, so a threshold cuts the blurred image. 0 for none.
    pub blur: f64,
    /// This level and darker is black.
    pub black: f64,
    /// This level and lighter is white. The levels between are spread evenly from black to white.
    /// The same as `black`: a threshold, with no grey between the two.
    pub white: f64,
}

impl Default for Tones {
    /// The image as it is.
    fn default() -> Tones {
        Tones { blur: 0.0, black: 0.0, white: 1.0 }
    }
}

impl Tones {
    /// What is wrong with these numbers, if anything is.
    pub(crate) fn wrong(&self) -> Option<String> {
        let Tones { blur, black, white } = *self;
        if !(blur.is_finite() && blur >= 0.0) {
            return Some(format!("the blur must be a length of 0 or more, not {blur}"));
        }
        if black == white {
            return (!(black > 0.0 && black < 1.0)).then(|| format!("the threshold must be between 0 and 100 %, not {} %", black * 100.0));
        }
        (!(black >= 0.0 && black < white && white <= 1.0))
            .then(|| format!("the black level ({} %) must be below the white level ({} %), both from 0 to 100 %", black * 100.0, white * 100.0))
    }

    /// `image`, its pixels `pixel` mm wide, as these tones read it; `tiled`: blurred on round its
    /// edges.
    pub(crate) fn read<'a>(&self, image: &'a Grey, pixel: f64, tiled: bool) -> Cow<'a, Grey> {
        let mut read = Cow::Borrowed(image);
        let sigma = self.blur / pixel;
        if sigma.is_finite() && sigma > NO_BLUR {
            read = Cow::Owned(read.map_values(|values, w, h| blurred(values, w, h, sigma.min(w.max(h) as f64), tiled)));
        }
        if self.black == self.white {
            read = Cow::Owned(read.map_values(|values, w, h| cut(values, w, h, self.black as f32, tiled)));
        } else if self.black != 0.0 || self.white != 1.0 {
            // Cut off at black and white before it is rounded: two levels that are one as an `f32`
            // are still two.
            let (black, span) = (self.black, self.white - self.black);
            let spread = |v: &f32| ((f64::from(*v) - black) / span).clamp(0.0, 1.0) as f32;
            read = Cow::Owned(read.map_values(|values, _, _| values.iter().map(spread).collect()));
        }
        read
    }
}

/// The pixel `i` steps along a line of `len`: past an end the end's own again, or (tiled) the
/// line's start.
fn along(i: i64, len: usize, tiled: bool) -> usize {
    let n = len.max(1) as i64;
    (if tiled { i.rem_euclid(n) } else { i.clamp(0, n - 1) }) as usize
}

/// The sum of a line's pixels from `l` before its first to `l` after it, as [`along`] reads them past
/// its ends: in a step for each pixel of the line, however far past them `l` reaches.
fn first_sum(line: &[f64], l: i64, tiled: bool) -> f64 {
    let n = line.len().max(1) as i64;
    let at = |i: i64| line.get(along(i, line.len(), tiled)).copied().unwrap_or(0.0);
    if tiled {
        // Whole rounds of the line, and the part of one left over.
        let (rounds, left) = ((2 * l + 1) / n, (2 * l + 1) % n);
        return rounds as f64 * line.iter().sum::<f64>() + (-l..left - l).map(at).sum::<f64>();
    }
    l as f64 * at(0) + (0..=l.min(n - 1)).map(at).sum::<f64>() + (l - n + 1).max(0) as f64 * at(n - 1)
}

/// `values` (`w` × `h`) blurred by a Gaussian of `sigma` pixels, as three box averages each way: a
/// box of `2 l + 1` whole pixels and a share `a` of one more at each end, which has exactly a
/// third of the variance. An image light to its edge stays so: past it the edge's pixels go on.
fn blurred(values: &[f32], w: usize, h: usize, sigma: f64, tiled: bool) -> Vec<f32> {
    let third = sigma * sigma / 3.0;
    let l = (((1.0 + 12.0 * third).sqrt() - 1.0) / 2.0).floor().max(0.0);
    let a = (2.0 * l + 1.0) * (3.0 * third - l * (l + 1.0)) / (6.0 * ((l + 1.0) * (l + 1.0) - third));
    let whole = 2.0 * l + 1.0 + 2.0 * a;
    let l = l as i64;
    let mut values = values.to_vec();
    let mut line = Vec::with_capacity(w.max(h));
    for (step, len, lines) in [(1usize, w, h), (w, h, w)] {
        for k in 0..lines {
            let start = if step == 1 { k * w } else { k };
            for _ in 0..3 {
                line.clear();
                line.extend((0..len).map(|i| f64::from(values.get(start + i * step).copied().unwrap_or(0.0))));
                let at = |i: i64| line.get(along(i, len, tiled)).copied().unwrap_or(0.0);
                let mut sum = first_sum(&line, l, tiled);
                for i in 0..len {
                    let c = i as i64;
                    if let Some(v) = values.get_mut(start + i * step) {
                        *v = ((sum + a * (at(c - l - 1) + at(c + l + 1))) / whole) as f32;
                    }
                    sum += at(c + l + 1) - at(c - l);
                }
            }
        }
    }
    values
}

/// `values` (`w` × `h`) cut in two at the level `at`: white from it up, black below. Where the
/// level passes it within a pixel, that pixel takes the share of it that is white, so a soft edge
/// comes out smooth rather than in steps as large as the pixels.
fn cut(values: &[f32], w: usize, h: usize, at: f32, tiled: bool) -> Vec<f32> {
    let get = |x: i64, y: i64| values.get(along(y, h, tiled) * w + along(x, w, tiled)).copied().unwrap_or(0.0);
    let mut out = Vec::with_capacity(values.len());
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let above = get(x, y) - at;
            // How much the level changes over this pixel, the way it changes most.
            let over = det::hypot(f64::from(get(x + 1, y) - get(x - 1, y)) / 2.0, f64::from(get(x, y + 1) - get(x, y - 1)) / 2.0) as f32;
            out.push(if above.abs() < over / 2.0 { above / over + 0.5 } else { f32::from(u8::from(above >= 0.0)) });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// One light pixel blurred: its levels keep their sum, and their variance about it is sigma
    /// squared each way (the box averages are made to have exactly that). Tiled, a pixel at the
    /// edge spreads on round to the far side. An even image stays as it is, to its edge.
    #[test]
    fn a_blur_spreads_a_pixel_by_its_radius() {
        for sigma in [0.3, 1.0, 2.7, 6.0] {
            let n = 81;
            let mut values = vec![0.0f32; n * n];
            values[40 * n + 40] = 1.0;
            let b = blurred(&values, n, n, sigma, false);
            let sum: f64 = b.iter().map(|v| f64::from(*v)).sum();
            assert!((sum - 1.0).abs() < 1e-4, "{sigma}: {sum}");
            for axis in 0..2 {
                let var: f64 = b.iter().enumerate().map(|(k, v)| f64::from(*v) * ([k % n, k / n][axis] as f64 - 40.0).det_powi(2)).sum();
                assert!((var - sigma * sigma).abs() < 1e-3 * sigma * sigma + 1e-4, "{sigma}: variance {var}");
            }
        }
        let mut corner = vec![0.0f32; 400];
        corner[0] = 1.0;
        let round = blurred(&corner, 20, 20, 2.0, true);
        assert!((round[1] - round[19]).abs() < 1e-6 && round[19] > 0.01, "{} {}", round[1], round[19]);
        assert!(blurred(&[0.7; 400], 20, 20, 3.0, false).iter().all(|v| (v - 0.7).abs() < 1e-5));
    }

    /// A line's first sum is that of the pixels one by one, for a reach within the line and for one
    /// many times as long. A blur as wide as an image a million pixels long and one high (its
    /// columns' sums once took a million steps each, hours in all) leaves an even image as it is.
    #[test]
    fn a_blur_far_wider_than_a_line_is_summed_at_once() {
        let line = [0.2, 0.9, 0.4, 0.7, 0.1];
        for n in 1..=line.len() {
            for (l, tiled) in (0..23).flat_map(|l| [(l, false), (l, true)]) {
                let one_by_one: f64 = (-l..=l).map(|i| line[along(i, n, tiled)]).sum();
                let sum = first_sum(&line[..n], l, tiled);
                assert!((sum - one_by_one).abs() < 1e-12, "{n} pixels, {l} each way, tiled {tiled}: {sum}, not {one_by_one}");
            }
        }
        let long = 1_000_000;
        for (w, h) in [(long, 1), (1, long)] {
            assert!(blurred(&vec![0.7; long], w, h, long as f64, false).iter().all(|v| (v - 0.7).abs() < 1e-5));
        }
    }

    /// Levels spread evenly from black to white, cut off past them; a threshold leaves two, and the
    /// pixel a soft edge passes within takes its share: a ramp rising 0.2 a pixel passes 0.5 a
    /// quarter of the way from the centre of the pixel at 0.45 to the next, at 0.65. Of the first,
    /// the quarter past the crossing (0.5 - 0.25) is white; all of the next is.
    #[test]
    fn levels_spread_and_a_threshold_cuts() {
        let read = |black, white, levels: &[f32]| {
            let image = Grey::new(levels.len(), 1, levels.to_vec()).unwrap();
            let tones = Tones { black, white, ..Tones::default() };
            assert_eq!(tones.wrong(), None);
            let read = tones.read(&image, 1.0, false).into_owned();
            (0..levels.len()).map(|i| read.at(i as f64 + 0.5, 0.5)).collect::<Vec<_>>()
        };
        let close = |got: Vec<f64>, want: &[f64]| assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5), "{got:?}, not {want:?}");
        close(read(0.2, 0.7, &[0.0, 0.2, 0.45, 0.7, 1.0]), &[0.0, 0.0, 0.5, 1.0, 1.0]);
        // Black and white so near that no `f32` lies between: above both is white.
        close(read(0.0, 1e-50, &[0.0, 0.5, 1.0]), &[0.0, 1.0, 1.0]);
        close(read(0.5, 0.5 + 1e-12, &[0.4, 0.5, 0.6]), &[0.0, 0.0, 1.0]);
        close(read(0.5, 0.5, &[0.0, 0.0, 1.0, 1.0]), &[0.0, 0.0, 1.0, 1.0]);
        close(read(0.5, 0.5, &[0.05, 0.25, 0.45, 0.65, 0.85]), &[0.0, 0.0, 0.25, 1.0, 1.0]);
    }

    #[test]
    fn tones_out_of_range_are_named() {
        let of = |blur, black, white| Tones { blur, black, white }.wrong().unwrap_or_default();
        assert!(of(-1.0, 0.0, 1.0).contains("blur") && of(f64::NAN, 0.0, 1.0).contains("blur"));
        assert!(of(0.0, 0.0, 0.0).contains("threshold") && of(0.0, 1.0, 1.0).contains("threshold"));
        assert!(of(0.0, 0.6, 0.4).contains("black level") && of(0.0, -0.1, 1.0).contains("black level"));
        assert!(of(0.0, 0.0, 1.1).contains("white level") && of(0.0, f64::NAN, 1.0).contains("level"));
        assert_eq!(of(0.0, 0.0, 1.0), "");
    }
}
