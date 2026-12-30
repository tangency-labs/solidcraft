//! The picture of a thread's groove, laid over the walls of cosmetic threads as a weld bead's texture
//! is ([`super::bead_texture`]): one groove and crest, repeated once a pitch. It is a shade over the
//! face's own colour, dark on the flank that faces down and light on the one that faces up, so a
//! thread reads as grooves on a part of any colour. The face shader knows nothing of threads.

use std::sync::{Arc, LazyLock};

use super::GpuImage;

/// Pixels a pitch.
const PIXELS: u32 = 64;
/// How much of the face the two flanks cover, with black and with white. On a plain grey body one
/// darkens about as much as the other lightens, so a thread keeps its part's brightness.
const DARK: f32 = 0.42;
const LIGHT: f32 = 0.26;
/// The picture's id among a scene's own ([`GpuImage::id`]): a bead's have the top bit set.
const ID: u64 = 1;

static PICTURE: LazyLock<Arc<Vec<u8>>> = LazyLock::new(|| Arc::new((0..PIXELS).flat_map(|i| shade((i as f32 + 0.5) / PIXELS as f32)).collect()));

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The shade `u` of the way up from one groove's root to the next's: the flank over the root faces
/// down, then comes the crest, plain, and the flank under the next root, which faces up.
fn shade(u: f32) -> [u8; 4] {
    let flank = |from: f32, to: f32| smoothstep(from, from + 0.06, u) * (1.0 - smoothstep(to - 0.1, to, u));
    let (ink, cover) = if u < 0.5 { (0, DARK * flank(0.0, 0.46)) } else { (255, LIGHT * flank(0.54, 1.0)) };
    [ink, ink, ink, (cover * 255.0).round() as u8]
}

/// The grooves of a scene's threads: the picture on each triangle of `region` ([`GpuImage::region`],
/// where `s` is a whole number at a groove's root), which moves with the motion slot in `moved_by`.
#[must_use]
pub fn grooves(region: Vec<[[f32; 5]; 3]>, moved_by: Vec<u32>) -> GpuImage {
    GpuImage {
        id: ID,
        version: 1,
        size: [PIXELS, 1],
        rgba: PICTURE.clone(),
        corners: [[0.0; 3]; 4],
        opacity: 1.0,
        region: Some(Arc::new(region)),
        moved_by,
        tiled: true,
        vanishes: true,
    }
}

/// Makes the picture's mip `levels` clearer the fewer pixels they give a pitch: whole from 4, as the
/// strokes over it are (`HATCH_FULL` in the shader), and none of it at 1. Black and white only even
/// out on one grey, so without this a far thread would tint its part.
pub(super) fn vanish(levels: &mut [([u32; 2], Vec<u8>)]) {
    for ([wide, _], pixels) in levels {
        let left = ((*wide as f32 - 1.0) / 3.0).clamp(0.0, 1.0);
        for alpha in pixels.iter_mut().skip(3).step_by(4) {
            *alpha = (f32::from(*alpha) * left).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dark over the root and light under it, plain at the root and the crest, and over a whole
    /// pitch near enough no change to a plain body's grey (about 0.42 on screen).
    #[test]
    fn a_groove_is_dark_over_its_root_light_under_it_and_even_over_a_pitch() {
        assert_eq!(shade(0.2), [0, 0, 0, 107]);
        assert_eq!(shade(0.8), [255, 255, 255, 66]);
        for plain in [0.0, 0.5, 1.0] {
            assert_eq!(shade(plain)[3], 0);
        }
        let grey = 0.42;
        let over: f32 = PICTURE
            .chunks_exact(4)
            .map(|p| {
                let cover = f32::from(p[3]) / 255.0;
                (f32::from(p[0]) / 255.0 - grey) * cover
            })
            .sum::<f32>()
            / PIXELS as f32;
        assert!(over.abs() < 0.02, "{over}");
    }

    /// The levels of 4 pixels a pitch and more are the picture's own; the last one shows nothing.
    #[test]
    fn a_groove_vanishes_as_it_gets_small() {
        let whole = super::super::bead_texture::mip_levels([PIXELS, 1], &PICTURE);
        let mut levels = whole.clone();
        vanish(&mut levels);
        for (before, after) in whole.iter().zip(&levels) {
            assert_eq!(before.0[0] >= 4, before == after, "{:?}", before.0);
        }
        assert!(matches!(levels.last(), Some(([1, 1], p)) if p[3] == 0), "{:?}", levels.last());
    }
}
