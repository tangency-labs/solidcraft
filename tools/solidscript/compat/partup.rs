//! Optional differential tests. See ../README.md for the two independent builds.
//! PartUp supplies the geometry and ordered frames. The lab reads the edited source.
#![forbid(unsafe_code)]

use solidscript_lab::{edit::set_literal, generator::points, rename::rename};

const PLATE: &str = include_str!("../../../docs/solidscript/examples/base.part");
const STRIP: &str = include_str!("../../../docs/solidscript/examples/strip.part");

fn compare(source: &str, target: &str, count: usize, blank_area: f64) {
    let preview = points(source, target).unwrap();
    let part = partup::parse(source).unwrap();
    let model = partup::evaluate(&part, &Default::default()).unwrap();
    let axes = &model.frame_sets["mount"];
    assert_eq!(axes.len(), count);
    assert_eq!(preview.len(), count);

    // A sorted point set or matching volume alone would miss a swapped index.
    for (axis, point) in axes.iter().zip(preview) {
        for i in 0..2 {
            assert!((axis.origin[i] - point.position[i]).abs() < 1e-8, "{target}[{}] on axis {i}: {source}", point.index);
        }
    }
    let expected = 6.0 * (blank_area - count as f64 * std::f64::consts::PI * 2.5 * 2.5);
    let actual = model.measurements();
    assert_eq!(actual.solids, 1);
    assert!((actual.volume - expected).abs() < 1e-5, "{source}");
}

#[test]
fn the_edited_formula_tracks_the_hole_axis_at_every_index() {
    let text = rename(STRIP, STRIP, "Index strip.site", "locate").unwrap();
    for pitch in [12, 14, 16, 18, 20] {
        let edited = set_literal(&text, &text, "Index strip.pitch", &pitch.to_string()).unwrap();
        for count in 2..=6 {
            let variant = set_literal(&edited, &edited, "Index strip.count", &count.to_string()).unwrap();
            compare(&variant, "Index strip.holes", count, 120. * 30.);
        }
    }
}

#[test]
fn grid_row_and_ring_preserve_order_after_rename_and_resize() {
    let grid = "grid(center: [0, 0], count: [2, 2], step: [span, 20 mm])";
    assert!(PLATE.contains(grid));
    for pattern in [grid, "row(from: [-span / 2, 0], to: [span / 2, 0], count: 4)", "ring(center: [0, 0], d: span / 3, count: 4, start: 30 deg)"] {
        let text = PLATE.replace(grid, pattern);
        let renamed = rename(&text, &text, "Base plate.bolts", "ports").unwrap();
        for span in [36, 40, 48, 60, 66, 72] {
            let edited = set_literal(&renamed, &renamed, "Base plate.span", &span.to_string()).unwrap();
            compare(&edited, "Base plate.ports", 4, 90. * 40.);
        }
    }
}
