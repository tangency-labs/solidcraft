//! DXF's palette: the colour each index stands for, and the index nearest a colour. The DXF this app
//! writes (R2000) colours an entity by index only, so any other colour is written as its nearest.
//!
//! The colours are the ones a sheet on white paper shows: 1 to 6 the pure colours, 7 black, 8 and 9
//! greys, and 10 to 249 twenty-four hues, each in five brightnesses, full and half as strong. The six
//! greys from 250 on are left out: programs show them differently, one index light here and dark there.

/// The brightest channel of each of a hue's five levels.
const LEVELS: [u32; 5] = [255, 165, 127, 76, 38];

/// The last index with a colour every program agrees on.
const LAST: u8 = 249;

/// The colour of `index` on white paper; `None` for 0 (the layer's or block's) and from 250.
pub(crate) fn index_rgb(index: u8) -> Option<[u8; 3]> {
    Some(match index {
        1 => [255, 0, 0],
        2 => [255, 255, 0],
        3 => [0, 255, 0],
        4 => [0, 255, 255],
        5 => [0, 0, 255],
        6 => [255, 0, 255],
        7 => [0, 0, 0],
        8 => [128, 128, 128],
        9 => [192, 192, 192],
        10..=LAST => hue_rgb(u32::from(index)),
        _ => return None,
    })
}

/// A colour of the 24 hues: tens pick the hue, a quarter of the way round from one pure or mixed colour
/// to the next at a time; units its level, an odd one with every channel halfway up to its brightest.
fn hue_rgb(index: u32) -> [u8; 3] {
    let (hue, shade) = (index / 10 - 1, index % 10);
    let top = LEVELS.get(shade as usize / 2).copied().unwrap_or(0);
    // A channel `quarters` of the way up, rounded down.
    let channel = |quarters: u32| {
        let value = if shade.is_multiple_of(2) { top * quarters / 4 } else { top * (4 + quarters) / 8 };
        value.min(255) as u8
    };
    let (up, down) = (channel(hue % 4), channel(4 - hue % 4));
    let (full, none) = (channel(4), channel(0));
    match hue / 4 {
        0 => [full, up, none],
        1 => [down, full, none],
        2 => [none, full, up],
        3 => [none, down, full],
        4 => [up, none, full],
        _ => [full, none, down],
    }
}

/// The index nearest `rgb` by the distance between their red, green and blue; the lowest of equals, so
/// a pure colour is its own index from 1 to 9.
pub(crate) fn nearest_index(rgb: [u8; 3]) -> u8 {
    let apart = |index: u8| index_rgb(index).map_or(u32::MAX, |to| rgb.iter().zip(to).map(|(a, b)| u32::from(a.abs_diff(b)).pow(2)).sum());
    (1..=LAST).min_by_key(|index| (apart(*index), *index)).unwrap_or(7)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Published colours of the palette on white paper: the first hues in every level, and the last.
    #[test]
    fn the_palette_is_the_published_one() {
        let published: [(u8, u32); 24] = [
            (1, 0xFF0000),
            (7, 0x000000),
            (8, 0x808080),
            (9, 0xC0C0C0),
            (10, 0xFF0000),
            (11, 0xFF7F7F),
            (12, 0xA50000),
            (13, 0xA55252),
            (14, 0x7F0000),
            (15, 0x7F3F3F),
            (16, 0x4C0000),
            (17, 0x4C2626),
            (18, 0x260000),
            (19, 0x261313),
            (20, 0xFF3F00),
            (21, 0xFF9F7F),
            (22, 0xA52900),
            (23, 0xA56752),
            (140, 0x00BFFF),
            (170, 0x0000FF),
            (246, 0x4C0013),
            (247, 0x4C262F),
            (248, 0x260009),
            (249, 0x261317),
        ];
        for (index, hex) in published {
            let [_, r, g, b] = hex.to_be_bytes();
            assert_eq!(index_rgb(index), Some([r, g, b]), "index {index}");
        }
        assert!([0, 250, 255].map(index_rgb).iter().all(Option::is_none), "the layer's colour, and greys programs disagree on");
    }

    /// Every colour of the palette comes back as itself; pure colours, black and the greys by their
    /// short index.
    #[test]
    fn a_colour_takes_its_nearest_index() {
        for index in 1..=LAST {
            let rgb = index_rgb(index).unwrap();
            assert_eq!(index_rgb(nearest_index(rgb)), Some(rgb), "index {index}");
        }
        let short = [[255, 0, 0], [255, 255, 0], [0, 255, 0], [0, 255, 255], [0, 0, 255], [255, 0, 255], [0, 0, 0], [128; 3], [192; 3]];
        assert_eq!(short.map(nearest_index), [1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!([[200, 16, 16], [254, 1, 0], [255, 255, 255], [10, 10, 10]].map(nearest_index), [12, 1, 9, 7]);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig { failure_persistence: None, ..Default::default() })]

        /// Any colour gets an index a DXF may hold, and none of the palette is nearer to it.
        #[test]
        fn no_other_index_is_nearer(rgb in proptest::prelude::any::<[u8; 3]>()) {
            let far = |to: [u8; 3]| rgb.iter().zip(to).map(|(a, b)| (i32::from(*a) - i32::from(b)).pow(2)).sum::<i32>();
            let index = nearest_index(rgb);
            proptest::prop_assert!((1..=LAST).contains(&index));
            let at = far(index_rgb(index).unwrap());
            proptest::prop_assert!((1..=LAST).filter_map(index_rgb).all(|to| far(to) >= at), "{:?} went to {}", rgb, index);
        }
    }
}
