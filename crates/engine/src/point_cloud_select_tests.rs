#![allow(clippy::unwrap_used)]
use solidcraft_doc::IDENTITY;
use solidcraft_doc::point_cloud::{ColorBy, Colors, Filter, Keep, PointCloud, Points, Up};
use solidcraft_geom::PointCloudIndex;

use super::*;
use crate::SectionPlane;

/// A cloud with the given points (mm), placed by `transform`.
fn cloud(points: &[[f32; 3]], transform: solidcraft_doc::Mat) -> PointCloud {
    let flat: Vec<f32> = points.iter().flatten().copied().collect();
    PointCloud {
        id: solidcraft_doc::ids::ObjectId::numbered(7),
        name: "Scan".into(),
        file: "scan.ply".into(),
        origin: Vec3::new(0.0, 0.0, 0.0),
        points: Points::new(flat.into()),
        colors: Colors::default(),
        source_points: points.len() as u64,
        units: "mm".into(),
        up: Up::Z,
        transform,
        point_size: 2.0,
        color_by: ColorBy::File,
        color: None,
        height_range: None,
        visible: true,
        complex: Default::default(),
        color_property: None,
        filters: Vec::new(),
        source: String::new(),
        max_points: None,
    }
}

/// A grid of samples 1 mm apart, `n` × `n` from (0, 0), at height `z`.
fn grid(n: usize, z: f32) -> Vec<[f32; 3]> {
    (0..n * n).map(|k| [(k % n) as f32, (k / n) as f32, z]).collect()
}

/// A top view: looking straight down from z = 100, an orthographic brush of `radius` mm around
/// (`cx`, `cy`), cut into cells 1 mm square.
struct Top {
    cx: f64,
    cy: f64,
    radius: f64,
}

impl Top {
    fn reach(&self) -> BrushReach {
        BrushReach { o: Vec3::new(self.cx, self.cy, 100.0), d: Vec3::new(0.0, 0.0, -1.0), a: self.radius, b: 0.0, cell_a: 0.5, cell_b: 0.0 }
    }
    fn under(&self, w: Vec3) -> Option<(i32, i32)> {
        let (dx, dy) = (w.x - self.cx, w.y - self.cy);
        (dx * dx + dy * dy <= self.radius * self.radius).then(|| (w.x.floor() as i32, w.y.floor() as i32))
    }
    /// `cover` gives, by cell, how deep along the brush's ray what hides the cloud lies.
    fn take(&self, c: &PointCloud, section: &[SectionPlane], mut cover: impl FnMut((i32, i32)) -> Option<f64>) -> Vec<usize> {
        let r = self.reach();
        samples_under_brush(c, None, &r, section, |w| self.under(w), |cell| cover(cell).map(|t| Cover { o: r.o, d: r.d, t }))
    }
}

/// Indices of `grid(n, _)` within `radius` of (`cx`, `cy`).
fn disk(n: usize, cx: f64, cy: f64, radius: f64) -> Vec<usize> {
    (0..n * n)
        .filter(|k| {
            let (x, y) = ((k % n) as f64 - cx, (k / n) as f64 - cy);
            x * x + y * y <= radius * radius
        })
        .collect()
}

/// Acceptance criterion 1 of #14351: add and subtract strokes give the expected set, and a
/// stroke over samples already selected adds no repeats.
#[test]
fn add_and_subtract_strokes_give_the_expected_set_without_repeats() {
    let c = cloud(&grid(20, 0.0), IDENTITY);
    let mut sel = SampleSelection::new(&c);
    let first = Top { cx: 5.0, cy: 5.0, radius: 3.0 };
    let second = Top { cx: 8.0, cy: 5.0, radius: 3.0 };
    let a = first.take(&c, &[], |_| None);
    assert_eq!(a, disk(20, 5.0, 5.0, 3.0));
    assert_eq!(sel.add(a.iter().copied()), a.len());
    // Over the same samples again: nothing new.
    assert_eq!(sel.add(a.iter().copied()), 0);
    let b = second.take(&c, &[], |_| None);
    sel.add(b.iter().copied());
    let mut union: Vec<usize> = a.iter().chain(&b).copied().collect();
    union.sort_unstable();
    union.dedup();
    assert_eq!(sel.indices().collect::<Vec<_>>(), union);
    assert_eq!(sel.count(), union.len());
    // Subtracting the first disk leaves what only the second covered.
    assert_eq!(sel.subtract(a.iter().copied()), a.len());
    let only_second: Vec<usize> = b.iter().copied().filter(|i| !a.contains(i)).collect();
    assert_eq!(sel.indices().collect::<Vec<_>>(), only_second);
    sel.clear();
    assert_eq!((sel.count(), sel.indices().count()), (0, 0));
    // Out of range indices are passed over.
    assert_eq!(sel.add([400, 10_000]), 0);
}

/// Acceptance criterion 2: a stroke over the front of a scan takes its front, not the patch
/// right behind it.
#[test]
fn a_rear_patch_behind_the_front_is_not_selected() {
    let mut pts = grid(10, 10.0);
    pts.extend(grid(10, 0.0));
    let c = cloud(&pts, IDENTITY);
    let got = Top { cx: 5.0, cy: 5.0, radius: 2.0 }.take(&c, &[], |_| None);
    assert!(!got.is_empty());
    assert!(got.iter().all(|&i| i < 100), "only the front (z = 10) patch: {got:?}");
}

/// Acceptance criterion 2: samples a body hides are not selected, and those in front of it are.
#[test]
fn samples_a_body_hides_are_not_selected() {
    let c = cloud(&grid(10, 0.0), IDENTITY);
    let brush = Top { cx: 5.0, cy: 5.0, radius: 3.0 };
    // A body at depth 50 (z = 50) over the cells with x < 5: the cloud at depth 100 is behind it.
    let got = brush.take(&c, &[], |(x, _)| (x < 5).then_some(50.0));
    assert!(!got.is_empty());
    assert!(got.iter().all(|i| i % 10 >= 5), "{got:?}");
    // A body behind the cloud hides nothing.
    let behind = brush.take(&c, &[], |_| Some(150.0));
    assert_eq!(behind, disk(10, 5.0, 5.0, 3.0));
}

/// Acceptance criterion 2: a filtered patch and a clipped patch are not selected.
#[test]
fn filtered_and_clipped_samples_are_not_selected() {
    let mut c = cloud(&grid(10, 0.0), IDENTITY);
    let brush = Top { cx: 5.0, cy: 5.0, radius: 3.0 };
    // Keep x >= 5 only.
    c.filters.push(Filter { property: "x".into(), keep: Keep::Range { range: [5.0, f64::INFINITY] } });
    let got = brush.take(&c, &[], |_| None);
    assert!(!got.is_empty() && got.iter().all(|i| i % 10 >= 5), "{got:?}");
    c.filters.clear();
    // A section keeping y <= 4 (its normal points at +y: the side cut away).
    let section = [SectionPlane { id: 1, origin: Vec3::new(0.0, 4.5, 0.0), normal: Vec3::new(0.0, 1.0, 0.0) }];
    let clipped = brush.take(&c, &section, |_| None);
    assert!(!clipped.is_empty() && clipped.iter().all(|i| i / 10 <= 4), "{clipped:?}");
}

/// Acceptance criterion 3: moving the cloud keeps its selection on the same samples, and a
/// stroke on the moved cloud takes the samples now under the brush.
#[test]
fn a_moved_cloud_keeps_its_selection_on_the_same_samples() {
    let mut c = cloud(&grid(10, 0.0), IDENTITY);
    let mut sel = SampleSelection::new(&c);
    sel.add(Top { cx: 2.0, cy: 2.0, radius: 1.5 }.take(&c, &[], |_| None));
    let before: Vec<usize> = sel.indices().collect();
    // 100 mm along X: same arrays, new placement.
    c.transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
    assert!(sel.fits(&c));
    assert_eq!(sel.indices().collect::<Vec<_>>(), before);
    // The same brush over the moved cloud's (102, 2) takes the same samples.
    assert_eq!(Top { cx: 102.0, cy: 2.0, radius: 1.5 }.take(&c, &[], |_| None), before);
}

/// Acceptance criterion 4: new arrays (a reload with reordered samples, a replacement) or another
/// cloud don't fit the selection; going back to the arrays it was made on does.
#[test]
fn a_reload_or_another_cloud_does_not_fit_and_the_old_arrays_do() {
    let c = cloud(&grid(4, 0.0), IDENTITY);
    let sel = SampleSelection::new(&c);
    assert!(sel.fits(&c));
    let mut reloaded = c.clone();
    let mut reversed = grid(4, 0.0);
    reversed.reverse();
    reloaded.points = Points::new(reversed.iter().flatten().copied().collect::<Vec<f32>>().into());
    assert!(!sel.fits(&reloaded), "same count, reordered: other samples under the same indices");
    let mut other = c.clone();
    other.id = solidcraft_doc::ids::ObjectId::numbered(8);
    assert!(!sel.fits(&other));
    // Undo back to the arrays the selection was made on (the document holds the same Arc).
    let undone = c.clone();
    assert!(sel.fits(&undone));
}

/// Another unit or up axis puts the same samples at new coordinates: the selection still fits
/// them, and a reload of the cloud then gives new samples it does not fit.
#[test]
fn another_unit_or_up_axis_keeps_the_selection() {
    let c = cloud(&grid(4, 0.0), IDENTITY);
    let mut sel = SampleSelection::new(&c);
    sel.add([1, 5]);
    let mut scaled = c.clone();
    scaled.points = c.points.moved(c.points.values().iter().map(|v| v * 10.0).collect::<Vec<f32>>().into());
    assert!(sel.fits(&scaled), "the file read in centimetres");
    let mut turned = scaled.clone();
    turned.set_up(Up::Y);
    assert!(sel.fits(&turned), "the file read with Y up");
    assert_eq!(sel.indices().collect::<Vec<_>>(), vec![1, 5]);
    let mut reloaded = turned.clone();
    reloaded.points = Points::new(turned.points.values().clone());
    assert!(!sel.fits(&reloaded), "read again: new samples, even at the same coordinates");
}

/// In a perspective view the cover is found along a cell's own ray, not the brush's: a plane at
/// z = 10 still hides a sample at z = 10.02 on that ray, and one at z = 10.05 behind it does not.
#[test]
fn a_cover_found_along_a_slanted_cell_ray_hides_what_lies_behind_it() {
    let cell = Vec3::new(40.0 / 401.0, 0.0, 399.0 / 401.0);
    let on_ray = |z: f64| cell * (z / cell.z);
    let s = on_ray(10.02);
    let c = cloud(&[[s.x as f32, s.y as f32, s.z as f32]], IDENTITY);
    let o = Vec3::new(0.0, 0.0, 0.0);
    let reach = BrushReach { o, d: Vec3::new(0.0, 0.0, 1.0), a: 2.0, b: 0.0, cell_a: 0.5, cell_b: 0.0 };
    let take = |plane_z: f64| samples_under_brush(&c, None, &reach, &[], |_| Some((0, 0)), |_| Some(Cover { o, d: cell, t: plane_z / cell.z }));
    assert!(take(10.0).is_empty(), "the plane in front hides it");
    assert_eq!(take(10.05), vec![0], "a plane behind it does not");
}

/// A brush over nothing, or with a broken ray, takes nothing.
#[test]
fn a_brush_over_nothing_takes_nothing() {
    let c = cloud(&grid(5, 0.0), IDENTITY);
    assert!(Top { cx: 50.0, cy: 50.0, radius: 2.0 }.take(&c, &[], |_| None).is_empty());
    let broken = BrushReach { o: Vec3::new(f64::NAN, 0.0, 0.0), d: Vec3::new(0.0, 0.0, -1.0), a: 1.0, b: 0.0, cell_a: 0.5, cell_b: 0.0 };
    assert!(samples_under_brush(&c, None, &broken, &[], |_| Some((0, 0)), |_| None).is_empty());
}

/// The index and a scan of every sample take the same samples.
#[test]
fn the_index_and_a_full_scan_agree() {
    let mut pts = grid(30, 5.0);
    pts.extend(grid(30, 0.0));
    let c = cloud(&pts, IDENTITY);
    let index = PointCloudIndex::new(c.points.values());
    let brush = Top { cx: 12.0, cy: 9.0, radius: 4.0 };
    let with = samples_under_brush(&c, Some(&index), &brush.reach(), &[], |w| brush.under(w), |_| None);
    assert_eq!(with, brush.take(&c, &[], |_| None));
    assert!(!with.is_empty());
}

#[test]
fn a_new_selection_never_shares_the_edit_mark_of_one_before_it() {
    let c = cloud(&grid(3, 0.0), IDENTITY);
    let mut a = SampleSelection::new(&c);
    a.add([1]);
    let (marked, count) = (a.edits(), a.count());
    // Cleared and painted elsewhere with as many samples: another mark all the same.
    let mut b = SampleSelection::new(&c);
    b.add([5]);
    assert_eq!(b.count(), count);
    assert_ne!(b.edits(), marked);
    let unchanged = b.edits();
    b.add([5]);
    assert_eq!(b.edits(), unchanged, "a change that changes nothing keeps the mark");
    b.clear();
    assert_ne!(b.edits(), unchanged);
}
