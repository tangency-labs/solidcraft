//! The second moments of area of the regions a plane cuts (#34014), from their exact boundary with
//! its holes, never from the display mesh, as a flat face's are
//! ([`solidcraft_doc::measure_moments`]).

use cad_values::{Region2, Vec2};
use solidcraft_doc::frame::Section;
use solidcraft_doc::measure_moments::FaceMoments;
pub(super) use solidcraft_doc::measure_moments::axes_on;

use crate::schema::inspect::AreaMoments;
use crate::schema::section::SecondMoments;

/// The area, centroid and second moments of `region`, taken about its centroid: the figures of a
/// region far from its plane's origin keep their digits.
fn about_centroid(region: &Region2) -> Section {
    let first = solidcraft_doc::frame::section(region);
    let near = solidcraft_doc::frame::placed(region, first.centroid.into(), Vec2::ZERO, 0.0);
    let [dx, dy] = first.centroid;
    let section = solidcraft_doc::frame::section(&near);
    let [cx, cy] = section.centroid;
    Section { centroid: [cx + dx, cy + dy], ..section }
}

/// The second moments of area of each of `regions`, and of all of them together with their
/// centroid, in the regions' coordinates. The whole is `None` without a region, and everything is
/// where a figure isn't finite.
pub(super) fn of_regions<'a>(regions: impl Iterator<Item = &'a Region2>) -> Option<(Vec<SecondMoments>, Option<([f64; 2], SecondMoments)>)> {
    let parts: Vec<Section> = regions.map(about_centroid).collect();
    let area: f64 = parts.iter().map(|p| p.area).sum();
    let mean = |i: usize| parts.iter().filter_map(|p| Some(p.area * p.centroid.get(i)?)).sum::<f64>() / area;
    let each: Vec<SecondMoments> = parts.iter().map(|p| SecondMoments { ixx_mm4: p.ixx, iyy_mm4: p.iyy, ixy_mm4: p.ixy }).collect();
    let mut whole = None;
    if !parts.is_empty() {
        let (cx, cy) = (mean(0), mean(1));
        let mut sum = SecondMoments { ixx_mm4: 0.0, iyy_mm4: 0.0, ixy_mm4: 0.0 };
        // The parallel axis theorem moves each region's moments to the common centroid.
        for p in &parts {
            let [x, y] = p.centroid;
            let (dx, dy) = (x - cx, y - cy);
            sum.ixx_mm4 += p.ixx + p.area * dy * dy;
            sum.iyy_mm4 += p.iyy + p.area * dx * dx;
            sum.ixy_mm4 += p.ixy + p.area * dx * dy;
        }
        whole = Some(([cx, cy], sum));
    }
    let finite = |m: &SecondMoments| [m.ixx_mm4, m.iyy_mm4, m.ixy_mm4].iter().all(|v| v.is_finite());
    let sound = each.iter().all(finite) && whole.as_ref().is_none_or(|(c, m)| c.iter().all(|v| v.is_finite()) && finite(m));
    sound.then_some((each, whole))
}

/// A flat face's second moments of area, as `inspect.measure` gives them.
pub(super) fn area_moments(found: FaceMoments) -> AreaMoments {
    AreaMoments {
        centroid: found.centroid.into(),
        x_axis: found.x_axis,
        y_axis: found.y_axis,
        ixx_mm4: found.ixx,
        iyy_mm4: found.iyy,
        ixy_mm4: found.ixy,
    }
}
